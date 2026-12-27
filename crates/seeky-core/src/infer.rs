//! Model Manifest v1 types, inference traits, errors, and events (SPEC-0005).
//!
//! This module holds only data and contracts: it depends on `std`, `serde`,
//! and `thiserror` (SPEC-0001-R14). Parsing, validation, ONNX Runtime,
//! tokenizers, and hashing live in `seeky-infer`.
//!
//! Requirement IDs refer to `docs/specs/SPEC-0005-model-manifest-and-ort-adapter.md`.

use serde::{Deserialize, Deserializer, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::ModelIdentity;
use crate::indexing::Processor;

/// Current Model Manifest schema version.
pub const MODEL_MANIFEST_SCHEMA_VERSION: u16 = 1;

/// Model role. Only `OcrTranscribe` may carry a decoder graph (ADR-0021).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    Embedding,
    Rerank,
    Sparse,
    Snippet,
    OcrDetect,
    OcrRecognize,
    OcrTranscribe,
}

impl ModelRole {
    /// `SPEC-0002` `ModelIdentity::task` string (SPEC-0005 §5.2).
    #[must_use]
    pub fn task(self) -> &'static str {
        match self {
            Self::Embedding => "embedder",
            Self::Rerank => "reranker",
            Self::Sparse => "sparse",
            Self::Snippet => "snippet",
            Self::OcrDetect => "ocr-det",
            Self::OcrRecognize => "ocr-rec",
            Self::OcrTranscribe => "ocr-transcribe",
        }
    }
}

/// ADR-0022 license classification.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenseStatus {
    Allowed,
    ReviewRequired,
}

/// License provenance block of a model manifest.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LicenseInfo {
    pub spdx: String,
    pub status: LicenseStatus,
    pub license_file: String,
    pub notice_file: String,
    pub upstream_url: Option<String>,
    pub use_policy_note: Option<String>,
}

/// One artifact file declared by a manifest, always a relative POSIX path.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Tensor element type declared in a manifest.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TensorDtype {
    I64,
    I32,
    F32,
    F16,
    Bool,
}

/// Semantic role of one graph input or output tensor.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TensorRole {
    InputIds,
    AttentionMask,
    TokenTypeIds,
    PositionIds,
    PixelValues,
    EncoderHiddenStates,
    PastKeyValues,
    Embeddings,
    LastHiddenState,
    Logits,
    SparseLogits,
    Boxes,
    RecognitionLogits,
    PresentKeyValues,
}

/// One named graph tensor.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TensorSpec {
    pub name: String,
    pub dtype: TensorDtype,
    pub role: TensorRole,
}

/// Pooling rule applied to the embedding output.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolingMode {
    InGraph,
    Cls,
    Mean,
    LastToken,
    None,
}

/// Activation applied to a component's output.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputActivation {
    None,
    Sigmoid,
    Relu,
    Log1pRelu,
}

impl OutputActivation {
    /// One output value of a model after this activation.
    #[must_use]
    pub fn apply(self, value: f32) -> f32 {
        match self {
            Self::None => value,
            Self::Sigmoid => 1.0 / (1.0 + (-value).exp()),
            Self::Relu => value.max(0.0),
            Self::Log1pRelu => value.max(0.0).ln_1p(),
        }
    }
}

/// Metric of the embedding space.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Dot,
    Cosine,
}

/// Modality of a component and of an embedding vector.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modality {
    Text,
    Image,
}

/// Embedding channel identifier (`"text"`, `"visual"`).
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChannelId(pub String);

impl ChannelId {
    /// Text channel; always exists (SPEC-0006 §4.3).
    #[must_use]
    pub fn text() -> Self {
        Self("text".to_string())
    }

    /// Visual channel; created only by a manifest that embeds images.
    #[must_use]
    pub fn visual() -> Self {
        Self("visual".to_string())
    }

    /// Borrowed identifier.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Graph I/O, pooling, and dimension of one component.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentIo {
    pub inputs: Vec<TensorSpec>,
    pub outputs: Vec<TensorSpec>,
    pub pooling: PoolingMode,
    pub normalize: bool,
    pub metric: Option<Metric>,
    pub dimension: Option<u32>,
    pub truncatable_to: Vec<u32>,
    pub output_activation: OutputActivation,
}

/// Padding side of the tokenizer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaddingSide {
    Right,
    Left,
}

/// How cross-encoder pairs are encoded.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairFormat {
    TokenizerPair,
    ConcatWithSeparator,
}

/// Tokenizer declaration of a text component.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenizerSpec {
    pub revision: String,
    pub files: Vec<ArtifactFile>,
    pub padding_side: PaddingSide,
    pub pad_id: u32,
    pub bos_id: Option<u32>,
    pub eos_id: Option<u32>,
    pub max_tokens: u32,
    pub add_special_tokens: bool,
    pub pair_format: Option<PairFormat>,
}

/// Workload-specific prompt templates.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromptTemplates {
    pub query: Option<String>,
    pub passage: Option<String>,
    pub instruction: Option<String>,
    pub fixed_transcription_prompt: Option<String>,
}

/// Image resize policy (WP-2.13).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizePolicy {
    ShortestEdge,
    LongestEdge,
    Exact,
    Letterbox,
}

/// Image interpolation kernel (WP-2.13).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    Bilinear,
    Bicubic,
}

/// Image color order (WP-2.13).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorSpace {
    Rgb,
    Bgr,
}

/// Image tensor layout (WP-2.13).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageLayout {
    Nchw,
    Nhwc,
}

/// Manifest-driven image preprocessing recipe (WP-2.13).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImagePreprocessingSpec {
    pub recipe_id: String,
    pub resize_policy: ResizePolicy,
    pub width: u32,
    pub height: u32,
    pub interpolation: Interpolation,
    pub color_space: ColorSpace,
    pub rescale_factor: f32,
    pub mean: [f32; 3],
    pub std: [f32; 3],
    pub layout: ImageLayout,
    pub token_budget: Option<u32>,
}

/// Greedy decoding strategy; only `Greedy` exists (ADR-0021).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GreedyStrategy {
    Greedy,
}

/// Deterministic greedy decode limits.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GreedyDecodeSpec {
    pub strategy: GreedyStrategy,
    pub max_new_tokens: u32,
    pub eos_token_ids: Vec<u32>,
    pub repetition_window: u32,
    pub cancel_check_interval: u32,
}

/// DB text-detection post-processing recipe of an `ocr-det` component
/// (SPEC-0009-R2, R9; WP-3.8).
///
/// The component's [`ImagePreprocessingSpec`] supplies normalization (rescale,
/// mean, std, color order, layout) and the detector's limit side: `width` is
/// the limit side length, `resize_policy` `shortest_edge` scales a page whose
/// shortest edge is below it up to it, and `longest_edge` scales a page whose
/// longest edge is above it down to it. Every number here comes from the
/// vendor recipe; none is compiled into the engine (P8).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DbDetectorSpec {
    /// A page whose longest side exceeds this is first scaled down to it.
    pub page_max_side: u32,
    /// A page whose shortest side is below this is first scaled up to it.
    pub page_min_side: u32,
    /// Every resized side is rounded to a multiple of this (network stride).
    pub size_multiple: u32,
    /// Probability above which a map pixel is text.
    pub binarize_threshold: f32,
    /// Minimum mean probability inside a candidate box.
    pub box_threshold: f32,
    /// Box expansion: offset distance = area * ratio / perimeter.
    pub unclip_ratio: f32,
    /// At most this many connected regions become boxes.
    pub max_candidates: u32,
    /// Boxes whose short side is below this (map pixels) are dropped.
    pub min_box_side: f32,
    /// Dilate the binary map with a 2x2 kernel before region extraction.
    pub dilate: bool,
    /// Boxes whose top edges differ by less than this (pixels) share a line.
    pub line_y_tolerance: u32,
    /// A crop at least this many times taller than wide is rotated 90 degrees.
    pub rotate_tall_crop_ratio: f32,
}

/// CTC recognition recipe of an `ocr-rec` component (SPEC-0009-R2, R9).
///
/// The component's [`ImagePreprocessingSpec`] supplies the line height
/// (`height`), the minimum padded width (`width`), and normalization.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CtcRecognizerSpec {
    /// UTF-8 character dictionary, one entry per line, in class order.
    pub dictionary: ArtifactFile,
    /// Class index of the CTC blank (the dictionary starts after it).
    pub blank_index: u32,
    /// Whether a space class follows the dictionary entries.
    pub append_space: bool,
    /// Lines whose mean character confidence is below this are dropped.
    pub min_line_score: f32,
}

/// OCR recipe carried by an `ocr-det`/`ocr-rec` component (SPEC-0009-R2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OcrComponentSpec {
    DbDetector(DbDetectorSpec),
    CtcRecognizer(CtcRecognizerSpec),
}

/// One component (text encoder, vision encoder, decoder, ...).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentSpec {
    pub name: String,
    pub modality: Modality,
    pub io: ComponentIo,
    pub tokenizer: Option<TokenizerSpec>,
    pub prompts: Option<PromptTemplates>,
    pub image_preprocessing: Option<ImagePreprocessingSpec>,
    pub decode: Option<GreedyDecodeSpec>,
    /// OCR detection/recognition recipe; only `ocr-det`/`ocr-rec` manifests
    /// carry it (additive, SPEC-0009 WP-3.8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr: Option<OcrComponentSpec>,
    pub variants: Vec<ModelVariant>,
    pub parity: ParitySpec,
}

/// Numeric precision of an exported variant.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Precision {
    Fp32,
    Fp16,
    Int8Dynamic,
    Int8StaticQdq,
    Int8WeightOnly,
    Int4MatmulNbits,
    PublishedMixed,
}

impl Precision {
    /// Stable label used in descriptors and cache paths.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Fp32 => "fp32",
            Self::Fp16 => "fp16",
            Self::Int8Dynamic => "int8_dynamic",
            Self::Int8StaticQdq => "int8_static_qdq",
            Self::Int8WeightOnly => "int8_weight_only",
            Self::Int4MatmulNbits => "int4_matmul_nbits",
            Self::PublishedMixed => "published_mixed",
        }
    }
}

/// Execution provider.
///
/// `WebGpu` is ONNX Runtime's native WebGPU execution provider, delivered as an
/// EP plugin library (Windows x64, Linux x64, macOS arm64). It runs the same
/// deployed graph as CPU and is selected only after parity and measurement
/// (SPEC-0012 R39+). CUDA is not a Seeky provider: 1.0 has no CUDA path
/// (ADR-0051).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum ProviderKind {
    #[serde(rename = "cpu")]
    Cpu,
    #[serde(rename = "openvino")]
    OpenVino,
    #[serde(rename = "qnn")]
    Qnn,
    #[serde(rename = "vitisai")]
    VitisAi,
    #[serde(rename = "coreml")]
    CoreMl,
    #[serde(rename = "webgpu")]
    WebGpu,
}

impl ProviderKind {
    /// Stable lowercase label used in descriptors and cache paths.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::OpenVino => "openvino",
            Self::Qnn => "qnn",
            Self::VitisAi => "vitisai",
            Self::CoreMl => "coreml",
            Self::WebGpu => "webgpu",
        }
    }

    /// The class of the processor this provider runs on (SPEC-0007-R76).
    ///
    /// `None` for a provider that does not ship: a plan that ships one decides.
    #[must_use]
    pub fn processor(self) -> Option<Processor> {
        match self {
            Self::Cpu => Some(Processor::Cpu),
            Self::WebGpu => Some(Processor::Gpu),
            Self::OpenVino | Self::Qnn | Self::VitisAi | Self::CoreMl => None,
        }
    }
}

/// Who supplies an execution provider (SPEC-0012 §4.1).
///
/// `Native` is the provider's own runtime library; `WindowsMl` is the same
/// provider kind delivered by the operating system. The distinction never
/// changes the model, variant, space recipe, or index generation
/// (SPEC-0012-R22); it exists so diagnostics can name the supplier.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
pub enum EpSupplier {
    #[default]
    #[serde(rename = "native")]
    Native,
    #[serde(rename = "windows_ml")]
    WindowsMl,
}

impl EpSupplier {
    /// Stable lowercase label used in descriptors and diagnostics.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::WindowsMl => "windows_ml",
        }
    }
}

/// Identity of one execution provider (SPEC-0012 §4.1, R1).
///
/// `device_index` distinguishes several GPUs or NPUs of the same kind and is
/// `0` for CPU and single-device NPUs. The type is pure data and carries no
/// ONNX Runtime type; `seeky-infer` maps it onto a runtime session.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderId {
    pub kind: ProviderKind,
    pub supplier: EpSupplier,
    pub device_index: u8,
}

impl ProviderId {
    /// The CPU provider, supplier `Native`, device `0`.
    #[must_use]
    pub const fn cpu() -> Self {
        Self {
            kind: ProviderKind::Cpu,
            supplier: EpSupplier::Native,
            device_index: 0,
        }
    }

    /// Stable label, for example `openvino/windows_ml/0`.
    #[must_use]
    pub fn label(&self) -> String {
        format!(
            "{}/{}/{}",
            self.kind.label(),
            self.supplier.label(),
            self.device_index
        )
    }
}

/// Static or dynamic tensor shapes of a variant.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShapeMode {
    Dynamic,
    StaticBuckets {
        batch_sizes: Vec<u32>,
        seq_lengths: Vec<u32>,
    },
}

/// Advisory hints for ONNX Runtime session creation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpHints {
    pub graph_optimization: Option<String>,
    pub requires_eager_attention: bool,
    pub cacheable_compiled_blob: bool,
    pub min_ort_version: Option<String>,
    pub min_driver_version: Option<String>,
}

/// One exported model variant.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelVariant {
    pub variant_id: String,
    pub precision: Precision,
    pub providers: Vec<ProviderKind>,
    pub shape_mode: ShapeMode,
    pub files: Vec<ArtifactFile>,
    pub parity_group: Option<String>,
    pub ep_hints: Option<EpHints>,
}

/// Metric used by a parity check.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParityMetric {
    Cosine,
    KendallTauB,
    LogitDelta,
    ExactText,
    CerDelta,
}

/// Method-specific parity thresholds (methodology §8.4/§8.9).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParityThresholds {
    pub min_mean_cosine: Option<f64>,
    pub min_neighbor_recall_at_100: Option<f64>,
    pub max_ndcg10_drop_points: Option<f64>,
    pub min_kendall_tau_b: Option<f64>,
    pub max_cer_delta_points: Option<f64>,
    pub min_cross_modal_recall_at_10: Option<f64>,
}

/// Parity vectors and the load-time tolerance of one component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParitySpec {
    pub vectors_file: ArtifactFile,
    pub reference_precision: Precision,
    pub metric: ParityMetric,
    pub load_check_tolerance: f64,
    pub thresholds: ParityThresholds,
}

/// A Model Manifest v1 document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelManifest {
    pub schema_version: u16,
    pub id: String,
    pub revision: String,
    pub role: ModelRole,
    pub modalities: Vec<Modality>,
    pub space_id: Option<String>,
    pub default_channel: Option<ChannelId>,
    pub languages: Vec<String>,
    pub license: LicenseInfo,
    pub components: Vec<ComponentSpec>,
    /// The usual difference between the highest and the lowest cosine of a
    /// full list by meaning of this model (ADR-0110); absent when unknown. It
    /// is no part of the vector space, so adding it embeds nothing again.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "usual_cosine_range"
    )]
    pub usual_cosine_range: Option<f64>,
}

/// Refuses a difference that two cosines cannot have. It is checked where the
/// field is read, so that every reader of a manifest refuses the document as
/// malformed.
fn usual_cosine_range<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    match Option::<f64>::deserialize(deserializer)? {
        Some(value) if !(value > 0.0 && value <= 2.0) => Err(serde::de::Error::custom(
            "usual_cosine_range must be above 0 and at most 2",
        )),
        value => Ok(value),
    }
}

/// Embedding-space elements of one generation (SPEC-0006 §4.3, ADR-0019).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceRecipe {
    pub space_id: String,
    pub model_id: String,
    pub revision: String,
    pub dimension: u32,
    pub tokenizer_revision: String,
    pub input_recipe_version: u32,
    pub parity_group: String,
    pub image_preprocessing: Option<String>,
}

/// Inference workload; selects a session pool and a prompt template.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Workload {
    Query,
    Indexing,
}

/// Provider selection policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderPolicy {
    /// CPU-only in WP-2.1; measured auto arrives with SPEC-0012.
    Auto,
    /// Explicit provider, still falling back to CPU on failure.
    Explicit(ProviderKind),
}

/// Cooperative cancellation handle shared across stages and micro-batches.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    /// New, uncancelled token.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Request cancellation.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Whether cancellation was requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// Runtime governor hint passed from `seeky-engine` (SPEC-0007, ADR-0025).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GovernorHint {
    pub indexing_threads: usize,
    /// Where the threads of the indexing sessions ask to run.
    pub indexing_placement: crate::ThreadPlacement,
    pub indexing_max_batch_size: usize,
    pub indexing_max_batch_tokens: usize,
    pub allow_discrete_gpu: bool,
}

/// Default indexing batch size (passages per `embed_passages` window).
pub const DEFAULT_INDEXING_BATCH_SIZE: usize = 128;
/// Default indexing token budget per window.
pub const DEFAULT_INDEXING_BATCH_TOKENS: usize = 32_768;
/// Floor of the token budget the batch knob derives (256 estimated tokens per
/// passage, never below one 8192-token window).
const MIN_INDEXING_BATCH_TOKENS: usize = 8192;
/// Benchmark knob for the batch-size sweep (SPEC-0007-R19 v0.6): a positive
/// integer replaces the default batch size and scales the token budget with it
/// (256 estimated tokens per passage). Like `SEEKY_CHUNK_PROFILE`, it exists so
/// `seeky-bench` can measure candidates; the released program does not know it.
pub const INDEXING_BATCH_ENV: &str = "SEEKY_INDEX_BATCH_SIZE";

/// The `(batch size, token budget)` defaults, honoring [`INDEXING_BATCH_ENV`].
#[must_use]
pub fn indexing_batch_defaults() -> (usize, usize) {
    static DEFAULTS: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
    *DEFAULTS.get_or_init(|| {
        batch_defaults_from(crate::measurement_variable(INDEXING_BATCH_ENV).as_deref())
    })
}

fn batch_defaults_from(value: Option<&str>) -> (usize, usize) {
    match value.and_then(|text| text.trim().parse::<usize>().ok()) {
        Some(size) if size > 0 => (
            size,
            MIN_INDEXING_BATCH_TOKENS.max(size.saturating_mul(256)),
        ),
        _ => (DEFAULT_INDEXING_BATCH_SIZE, DEFAULT_INDEXING_BATCH_TOKENS),
    }
}

impl Default for GovernorHint {
    fn default() -> Self {
        let (size, tokens) = indexing_batch_defaults();
        Self {
            indexing_threads: default_indexing_threads(),
            indexing_placement: crate::ThreadPlacement::default(),
            indexing_max_batch_size: size,
            indexing_max_batch_tokens: tokens,
            allow_discrete_gpu: false,
        }
    }
}

#[cfg(test)]
mod batch_default_tests {
    use super::*;

    #[test]
    fn batch_knob_scales_tokens_and_ignores_invalid_values() {
        assert_eq!(batch_defaults_from(None), (128, 32_768));
        assert_eq!(batch_defaults_from(Some("0")), (128, 32_768));
        assert_eq!(batch_defaults_from(Some("abc")), (128, 32_768));
        assert_eq!(batch_defaults_from(Some("8")), (8, 8192));
        assert_eq!(batch_defaults_from(Some("128")), (128, 32_768));
    }
}

fn logical_processors() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

fn default_query_threads() -> usize {
    logical_processors().clamp(1, 8)
}

fn default_indexing_threads() -> usize {
    (logical_processors() / 2).max(1)
}

/// Session and pool configuration for one loaded component.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionConfig {
    pub provider_policy: ProviderPolicy,
    /// Optional policy for the text indexing session (SPEC-0012-R52).
    pub indexing_provider_policy: Option<ProviderPolicy>,
    pub query_intra_op_threads: usize,
    pub indexing_intra_op_threads: usize,
    /// Where the threads of the indexing sessions ask to run. The default asks
    /// for nothing.
    pub indexing_placement: crate::ThreadPlacement,
    pub inter_op_threads: usize,
    pub indexing_max_batch_size: usize,
    pub indexing_max_batch_tokens: usize,
    pub truncation_dimension: Option<u32>,
    pub allow_review_required_license: bool,
    /// A measurement-purpose load (the speed test): its sessions are probes,
    /// so the provider layer reports no `ProviderSelected` for them
    /// (SPEC-0012-R50). `false` for every load that serves.
    pub measurement: bool,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            provider_policy: ProviderPolicy::Auto,
            indexing_provider_policy: None,
            query_intra_op_threads: default_query_threads(),
            indexing_intra_op_threads: default_indexing_threads(),
            indexing_placement: crate::ThreadPlacement::default(),
            inter_op_threads: 1,
            indexing_max_batch_size: 32,
            indexing_max_batch_tokens: 8192,
            truncation_dimension: None,
            allow_review_required_license: false,
            measurement: false,
        }
    }
}

/// Public, path-free description of one loaded model component.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveModelDescriptor {
    pub role: ModelRole,
    pub id: String,
    pub revision: String,
    pub component: String,
    pub modality: Modality,
    pub variant_id: String,
    pub precision: Precision,
    pub provider: ProviderKind,
    pub dimension: Option<u32>,
    pub space_id: Option<String>,
    pub parity_group: Option<String>,
    pub tokenizer_revision: Option<String>,
    pub preprocessing: String,
    pub sha256: String,
}

impl ActiveModelDescriptor {
    /// `SPEC-0002` `ModelIdentity` for telemetry and probes.
    #[must_use]
    pub fn model_identity(&self) -> ModelIdentity {
        ModelIdentity {
            task: self.role.task().to_string(),
            id: self.id.clone(),
            revision: self.revision.clone(),
            variant: self.variant_id.clone(),
            dimension: self.dimension,
        }
    }

    /// `SPEC-0006` `SpaceRecipe`; `None` for non-embedding roles or a variant
    /// without a parity group (such a variant can never write vectors).
    #[must_use]
    pub fn space_recipe(&self, input_recipe_version: u32) -> Option<SpaceRecipe> {
        if self.role != ModelRole::Embedding {
            return None;
        }
        let space_id = self.space_id.clone()?;
        let dimension = self.dimension?;
        let parity_group = self.parity_group.clone()?;
        Some(SpaceRecipe {
            space_id,
            model_id: self.id.clone(),
            revision: self.revision.clone(),
            dimension,
            tokenizer_revision: self.tokenizer_revision.clone().unwrap_or_default(),
            input_recipe_version,
            parity_group,
            image_preprocessing: if self.modality == Modality::Image {
                Some(self.preprocessing.clone())
            } else {
                None
            },
        })
    }

    /// Whether a vector from this descriptor may be written to a generation.
    #[must_use]
    pub fn is_write_eligible(&self) -> bool {
        self.parity_group.is_some()
    }
}

/// Embedding output tagged with space provenance.
#[derive(Clone, Debug)]
pub struct TaggedVector {
    pub space_id: String,
    pub parity_group: Option<String>,
    pub modality: Modality,
    pub values: Vec<f32>,
}

/// Text bi-encoder capability (supersedes the PoC `seeky_infer::Embedder`).
pub trait TextEmbedder: Send + Sync {
    fn descriptor(&self) -> &ActiveModelDescriptor;
    fn query_provider(&self) -> ProviderKind {
        self.descriptor().provider
    }
    /// Provider serving passage embeddings, which may differ from queries.
    fn indexing_provider(&self) -> ProviderKind {
        self.descriptor().provider
    }
    /// Recommended (passages, padded tokens) cap for one inference call.
    fn recommended_indexing_batch(&self) -> Option<(usize, usize)> {
        None
    }
    /// Refresh an indexing session's power permission at a job boundary.
    fn refresh_indexing_power_permission(&self, _allowed: &dyn Fn() -> bool) {}
    fn dimension(&self) -> u32;
    /// `usual_cosine_range` of the manifest of this model; `None` when the
    /// manifest has none.
    fn usual_cosine_range(&self) -> Option<f64> {
        None
    }
    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError>;
    fn embed_passages(
        &self,
        passages: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError>;
    fn apply_governor_hint(&self, hint: GovernorHint) -> Result<(), InferError>;
    /// Release the indexing session and its CPU arena without touching the
    /// query session. Idempotent and safe when no indexing session is loaded;
    /// the next `embed_passages` rebuilds it lazily (ADR-0064). The default is
    /// a no-op for embedders that hold no separate indexing session.
    fn release_indexing_session(&self) {}
    /// Toggle fail-open per-run ORT arena shrinkage on the indexing session
    /// when soft memory pressure or crawl mode is active (ADR-0071,
    /// SPEC-0005-R31). The default is a no-op.
    fn set_indexing_arena_shrink(&self, _shrink: bool) {}
}

/// Options for progressive cross-encoder reranking (ADR-0027).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RerankOptions {
    pub max_pairs: usize,
    pub max_pair_tokens: usize,
    pub micro_batch_size: usize,
}

impl Default for RerankOptions {
    fn default() -> Self {
        Self {
            max_pairs: 100,
            max_pair_tokens: 512,
            micro_batch_size: 4,
        }
    }
}

/// Cross-encoder reranker capability (query-latency pool, cancellable, fail-open).
pub trait CrossEncoderReranker: Send + Sync {
    fn descriptor(&self) -> &ActiveModelDescriptor;

    /// The provider serving this reranker right now (SPEC-0012-R62).
    ///
    /// The descriptor names the provider the component was loaded for; a
    /// runtime fallback moves the live session to CPU without replacing it, so
    /// diagnostics read this instead of the descriptor.
    fn active_provider(&self) -> ProviderKind {
        self.descriptor().provider
    }

    /// `output_activation` of the manifest of this model, which
    /// [`Self::score_pairs`] has applied to what it returns.
    fn output_activation(&self) -> OutputActivation {
        OutputActivation::None
    }

    fn score_pairs(
        &self,
        query: &str,
        passages: &[&str],
        options: RerankOptions,
        cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError>;
}

/// Learned sparse vector: sorted by `token_id` ascending, finite positive weights.
#[derive(Clone, Debug, PartialEq)]
pub struct SparseVector {
    pub entries: Vec<(u32, f32)>,
}

/// Learned sparse encoder capability.
pub trait SparseEncoder: Send + Sync {
    fn descriptor(&self) -> &ActiveModelDescriptor;
    fn encode_query(&self, text: &str) -> Result<SparseVector, InferError>;
    fn encode_passages(
        &self,
        passages: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<SparseVector>, InferError>;
}

/// Encoded image format accepted across the `seeky-core` boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum EncodedImageFormat {
    Png,
    Jpeg,
    Webp,
}

/// Image input passed without exposing codec crates.
#[derive(Clone, Copy, Debug)]
pub enum ImageInput<'a> {
    Encoded {
        format: EncodedImageFormat,
        bytes: &'a [u8],
    },
    Rgb8 {
        width: u32,
        height: u32,
        bytes: &'a [u8],
    },
}

/// Optional vision embedding capability (WP-2.13, ADR-0023).
pub trait VisionEmbedder: Send + Sync {
    fn descriptor(&self) -> &ActiveModelDescriptor;
    fn dimension(&self) -> u32;
    fn embed_image_query(&self, image: ImageInput<'_>) -> Result<TaggedVector, InferError>;
    fn embed_images(
        &self,
        images: &[ImageInput<'_>],
        cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError>;
    fn unload(&self);
}

/// Result of one deterministic OCR transcription.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OcrTranscription {
    pub text: String,
    pub tokens_generated: u32,
    pub stopped_at_limit: bool,
    pub stopped_by_repetition_guard: bool,
}

/// Gated split-graph OCR transcription runner (ADR-0019, ADR-0021).
pub trait OcrTranscriber: Send + Sync {
    fn descriptor(&self) -> &ActiveModelDescriptor;
    fn transcribe_page(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<OcrTranscription, InferError>;
}

/// One transcribed line of a page (SPEC-0009 §4.1).
#[derive(Clone, Debug, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub confidence: Option<f32>,
}

/// Wall-clock durations of one page's OCR stages (SPEC-0009-R37).
///
/// Additive and optional: an engine that times nothing reports `None` in
/// [`OcrPageText::stage_timings`], and a reader that ignores the field behaves
/// exactly as before it existed. The durations describe the same page the
/// transcript came from and never take part in [`OcrPageText`] equality.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct OcrStageTimings {
    /// The detection pass: the detector graph over the prepared page.
    pub detection: Duration,
    /// The recognition pass: the line crops and every recognizer batch.
    pub recognition: Duration,
    /// The whole page transcription, of which the two above are parts.
    pub page: Duration,
}

/// Verbatim transcription of one page (SPEC-0009-R8).
#[derive(Clone, Debug)]
pub struct OcrPageText {
    /// Lines joined with `\n`; NFC is applied by the caller's normalizer.
    pub text: String,
    /// Lines in the reading order the engine produced.
    pub lines: Vec<OcrLine>,
    /// Mean line confidence; `None` when the engine scores nothing.
    pub mean_confidence: Option<f32>,
    /// Stage durations when the engine times them (SPEC-0009-R37); `None` when
    /// it does not, such as the OS component.
    pub stage_timings: Option<OcrStageTimings>,
}

impl PartialEq for OcrPageText {
    /// The transcript alone: two transcriptions of one page are equal whether
    /// or not either of them was timed (SPEC-0009-R37).
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && self.lines == other.lines
            && self.mean_confidence == other.mean_confidence
    }
}

/// OCR tier (SPEC-0009-R1): the CPU default or the optional GPU pack.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum OcrTier {
    #[default]
    CpuDefault,
    GpuPack,
}

/// The only entry point through which the engine obtains transcribed text
/// (SPEC-0009-R7, R8; SPEC-0005 v1.1 amendment A-1).
///
/// No member accepts a prompt, temperature, or sampling parameter.
pub trait OcrEngine: Send + Sync {
    /// Identity for provenance and reporting (R19): the model id and upstream
    /// revision of an asset, or the API name and revision of an OS component.
    fn identity(&self) -> &crate::OcrCapabilityIdentity;

    /// Model facts, only for a redistributed model-backed engine; the OS
    /// component returns `None` rather than fabricating them (R7).
    fn descriptor(&self) -> Option<&ActiveModelDescriptor> {
        None
    }

    /// The provider serving this OCR engine right now (SPEC-0012-R62).
    ///
    /// The descriptor names the provider the engine was loaded for; a runtime
    /// fallback moves the live sessions to CPU without replacing the engine, so
    /// diagnostics read this instead of the descriptor. An engine with no
    /// descriptor (the OS component) reports CPU.
    fn active_provider(&self) -> ProviderKind {
        self.descriptor()
            .map_or(ProviderKind::Cpu, |descriptor| descriptor.provider)
    }

    /// Tier of this engine (default: the CPU default tier).
    fn tier(&self) -> OcrTier {
        OcrTier::CpuDefault
    }

    /// Declared languages; empty means "not declared" (R15).
    fn supported_languages(&self) -> &[String] {
        &[]
    }

    /// Transcribe one page: its text, lines, and mean confidence (R8).
    ///
    /// # Errors
    ///
    /// A typed [`InferError`]: malformed image input, a runtime failure, or
    /// cancellation. Never carries page content.
    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError>;

    /// Page text only; a provided method so the two forms cannot diverge (R8).
    ///
    /// # Errors
    ///
    /// Exactly those of [`OcrEngine::recognize_page_detailed`].
    fn recognize_page(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<String, InferError> {
        self.recognize_page_detailed(image, cancel)
            .map(|page| page.text)
    }

    /// Release sessions under memory pressure (default: no-op).
    fn unload(&self) {}
}

/// Why a manifest failed validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManifestViolation {
    SchemaVersion,
    Manifest,
    Identifier,
    IdentifierDuplicate,
    PathRule,
    PathEscape,
    License,
    LicenseMissing,
    RoleInvariant,
    ModalityInvariant,
    TokenizerInvariant,
    IoSpec,
    PromptsNotAllowed,
    DecodeNotAllowed,
    DecodeMissing,
    NumericInvariant,
    TruncationDimension,
    ParityInvariant,
    ShapeMode,
    EmptyList,
    FileEntry,
    HashForm,
    TensorRole,
}

/// Kind of artifact a load step required.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum AssetKind {
    ModelWeights,
    ExternalData,
    Tokenizer,
    ParityVectors,
    License,
    Notice,
    Runtime,
    CacheDir,
}

/// Tokenizer failure class.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum TokenizerErrorKind {
    Unreadable,
    Encode,
    Decode,
    UnsupportedPairFormat,
    Truncation,
}

/// Why an image input was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ImageErrorReason {
    Empty,
    Malformed,
    Oversized,
    EncodedUnsupported,
    DimensionsMismatch,
    UnsupportedLayout,
}

/// Why a non-CPU provider was abandoned.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum FallbackReason {
    LoadFailed,
    ParityFailed,
    RuntimeFailed,
    Unsupported,
    /// It served, but the CPU indexes clearly faster (SPEC-0012-R67).
    SlowerThanCpu,
    /// Other programs left too little memory on the card for a session; the next
    /// load looks again (SPEC-0012-R68).
    DeviceMemoryLow,
}

/// Why the CPU replaces an accelerator that could serve again after a restart
/// (SPEC-0012-R70).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuStandIn {
    /// A session failed while serving (SPEC-0012-R7).
    Failed,
    /// The CPU indexes clearly faster (SPEC-0012-R67).
    Slower,
    /// The card had too little free memory for the text model (SPEC-0012-R68).
    LowMemory,
}

/// The state behind [`CpuStandIn`]. The model registry writes it where it
/// decides, and the engine reads it without waiting for a load, a search, or a
/// batch (SPEC-0012-R70).
#[derive(Debug, Default)]
pub struct CpuStandInState {
    /// The first loss of an accelerator that was serving.
    stopped: Mutex<Option<CpuStandIn>>,
    text_lacks_memory: AtomicBool,
}

impl CpuStandInState {
    /// An accelerator stopped serving. Later losses do not replace the first.
    pub fn stopped(&self, reason: CpuStandIn) {
        self.first_loss().get_or_insert(reason);
    }

    /// The accelerators may be tried again (SPEC-0012 §5.6).
    pub fn retry(&self) {
        *self.first_loss() = None;
    }

    #[must_use]
    pub fn reason(&self) -> Option<CpuStandIn> {
        let stopped = *self.first_loss();
        stopped.or_else(|| self.text_lacks_memory().then_some(CpuStandIn::LowMemory))
    }

    /// One copied value: a panic elsewhere cannot leave it half written.
    fn first_loss(&self) -> MutexGuard<'_, Option<CpuStandIn>> {
        self.stopped.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the last load of the text model, or the last rebuild of its
    /// indexing session, found too little free memory on the card (SPEC-0012-R68).
    pub fn set_text_lacks_memory(&self, lacks: bool) {
        self.text_lacks_memory.store(lacks, Ordering::SeqCst);
    }

    #[must_use]
    pub fn text_lacks_memory(&self) -> bool {
        self.text_lacks_memory.load(Ordering::SeqCst)
    }
}

/// Typed inference failure. No free-text catch-all variant (SPEC-0005-R9).
#[derive(Debug, thiserror::Error)]
pub enum InferError {
    #[error("invalid model manifest: {reason:?} at field {field}")]
    ManifestInvalid {
        reason: ManifestViolation,
        field: &'static str,
    },
    #[error("invalid relative asset path in manifest")]
    InvalidAssetPath,
    #[error("model license rejected: {spdx}")]
    LicenseRejected { spdx: String },
    #[error("required model asset missing: {kind:?}")]
    MissingAsset { kind: AssetKind },
    #[error("asset checksum mismatch for {kind:?}")]
    ChecksumMismatch { kind: AssetKind },
    #[error("component '{component}' not declared in manifest")]
    ComponentNotFound { component: &'static str },
    #[error("no compatible variant for provider {provider:?}")]
    NoCompatibleVariant { provider: ProviderKind },
    #[error("truncation dimension {requested} not supported by model")]
    InvalidTruncationDimension { requested: u32 },
    #[error("execution provider {provider:?} unavailable")]
    ProviderUnavailable { provider: ProviderKind },
    #[error(
        "parity check failed for provider {provider:?}: measured {measured:.4}, required {required:.4}"
    )]
    ParityFailed {
        provider: ProviderKind,
        measured: f64,
        required: f64,
    },
    #[error("tokenizer error: {kind:?}")]
    Tokenizer { kind: TokenizerErrorKind },
    #[error("invalid image input: {reason:?}")]
    InvalidImage { reason: ImageErrorReason },
    #[error("tensor shape mismatch: expected {expected}, got {got}")]
    ShapeMismatch { expected: String, got: String },
    #[error("model produced non-finite floating-point output")]
    NonFiniteOutput,
    #[error("inference runtime error (code {code})")]
    Runtime { provider: ProviderKind, code: i32 },
    #[error("inference cancelled")]
    Cancelled,
    #[error("io error: {0:?}")]
    Io(std::io::ErrorKind),
}

/// Typed inference event emitted to the engine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InferEvent {
    ProviderFallback {
        model_id: String,
        revision: String,
        component: String,
        from: ProviderKind,
        to: ProviderKind,
        reason: FallbackReason,
    },
    ParityVerified {
        model_id: String,
        revision: String,
        component: String,
        variant_id: String,
        provider: ProviderKind,
        passed: bool,
    },
    VisionComponentUnloaded {
        model_id: String,
        revision: String,
    },
}

/// Event sink supplied by the engine or a test.
pub trait InferEventSink: Send + Sync {
    fn emit(&self, event: InferEvent);
}

/// Sink that drops every event.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopEventSink;

impl InferEventSink for NoopEventSink {
    fn emit(&self, _event: InferEvent) {}
}

#[cfg(test)]
// SPEC-0005-R8: `seeky-core` depends only on std, serde, and thiserror.
mod tests {
    use super::*;

    // SPEC-0012-R45
    #[test]
    fn provider_kind_serializes_webgpu_and_has_no_cuda() {
        // Exhaustive over the enum: adding a kind forces this list to change.
        let kinds = [
            ProviderKind::Cpu,
            ProviderKind::OpenVino,
            ProviderKind::Qnn,
            ProviderKind::VitisAi,
            ProviderKind::CoreMl,
            ProviderKind::WebGpu,
        ];
        assert_eq!(kinds.len(), 6);
        assert_eq!(ProviderKind::WebGpu.label(), "webgpu");
        assert!(
            kinds
                .iter()
                .all(|kind| !kind.label().eq_ignore_ascii_case("cuda")),
            "CUDA is not a provider kind"
        );
    }

    // SPEC-0007-R76: a provider that ships is a CPU or a GPU; any other one
    // gives no value, which is better than a guess.
    #[test]
    fn a_provider_that_does_not_ship_has_no_processor() {
        assert_eq!(ProviderKind::Cpu.processor(), Some(Processor::Cpu));
        assert_eq!(ProviderKind::WebGpu.processor(), Some(Processor::Gpu));
        for kind in [
            ProviderKind::OpenVino,
            ProviderKind::Qnn,
            ProviderKind::VitisAi,
            ProviderKind::CoreMl,
        ] {
            assert_eq!(kind.processor(), None, "{}", kind.label());
        }
        for (processor, name) in [(Processor::Cpu, "\"cpu\""), (Processor::Gpu, "\"gpu\"")] {
            assert_eq!(serde_json::to_string(&processor).expect("serializes"), name);
            let parsed: Processor = serde_json::from_str(name).expect("loads");
            assert_eq!(parsed, processor);
        }
    }

    fn descriptor(role: ModelRole, parity_group: Option<&str>) -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role,
            id: "embed/example/v1".into(),
            revision: "r1".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: "fp32-cpu".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: Some(384),
            space_id: Some("example/2026.11".into()),
            parity_group: parity_group.map(ToString::to_string),
            tokenizer_revision: Some("tok-v1".into()),
            preprocessing: "tok-v1/512/right/1/in_graph/true/384".into(),
            sha256: "a".repeat(64),
        }
    }

    #[test]
    fn text_embedder_is_send_sync() {
        fn assert_send_sync<T: Send + Sync + ?Sized>() {}
        assert_send_sync::<dyn TextEmbedder>();
        assert_send_sync::<dyn CrossEncoderReranker>();
        assert_send_sync::<dyn SparseEncoder>();
        assert_send_sync::<dyn OcrTranscriber>();
        assert_send_sync::<dyn VisionEmbedder>();
    }

    // SPEC-0005-R31: the default release is a safe no-op.
    #[test]
    fn default_indexing_session_release_is_a_noop() {
        struct NoopEmbedder {
            descriptor: ActiveModelDescriptor,
        }
        impl TextEmbedder for NoopEmbedder {
            fn descriptor(&self) -> &ActiveModelDescriptor {
                &self.descriptor
            }
            fn dimension(&self) -> u32 {
                384
            }
            fn embed_query(&self, _text: &str) -> Result<TaggedVector, InferError> {
                Err(InferError::Cancelled)
            }
            fn embed_passages(
                &self,
                _passages: &[&str],
                _cancel: &CancelToken,
            ) -> Result<Vec<TaggedVector>, InferError> {
                Err(InferError::Cancelled)
            }
            fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
                Ok(())
            }
        }
        let embedder = NoopEmbedder {
            descriptor: descriptor(ModelRole::Embedding, None),
        };
        embedder.release_indexing_session();
        embedder.release_indexing_session();
    }

    // SPEC-0005-R7
    #[test]
    fn active_model_descriptor_matches_spec0002_snapshot() {
        let identity = descriptor(ModelRole::Embedding, Some("pg-v1")).model_identity();
        assert_eq!(identity.task, "embedder");
        assert_eq!(identity.id, "embed/example/v1");
        assert_eq!(identity.revision, "r1");
        assert_eq!(identity.variant, "fp32-cpu");
        assert_eq!(identity.dimension, Some(384));
        assert_eq!(ModelRole::Rerank.task(), "reranker");
        assert_eq!(ModelRole::OcrTranscribe.task(), "ocr-transcribe");
    }

    // SPEC-0005-R7
    #[test]
    fn space_recipe_derives_from_manifest_and_parity_group() {
        let recipe = descriptor(ModelRole::Embedding, Some("pg-v1"))
            .space_recipe(1)
            .expect("recipe");
        assert_eq!(recipe.space_id, "example/2026.11");
        assert_eq!(recipe.model_id, "embed/example/v1");
        assert_eq!(recipe.dimension, 384);
        assert_eq!(recipe.tokenizer_revision, "tok-v1");
        assert_eq!(recipe.parity_group, "pg-v1");
        assert_eq!(recipe.input_recipe_version, 1);
        assert_eq!(recipe.image_preprocessing, None);
    }

    // SPEC-0005-R7, SPEC-0005-R17
    #[test]
    fn variant_without_parity_group_cannot_write() {
        let without_group = descriptor(ModelRole::Embedding, None);
        assert!(without_group.space_recipe(1).is_none());
        assert!(!without_group.is_write_eligible());
        assert!(
            descriptor(ModelRole::Embedding, Some("pg-v1")).is_write_eligible(),
            "a parity-grouped variant is write-eligible"
        );
    }

    // SPEC-0005-R7
    #[test]
    fn non_embedding_roles_have_no_space_recipe() {
        assert!(
            descriptor(ModelRole::Rerank, Some("pg-v1"))
                .space_recipe(1)
                .is_none()
        );
    }

    /// A manifest with the given extra member, as JSON text.
    fn manifest_json(extra: &str) -> String {
        format!(
            r#"{{"schema_version":1,"id":"embed/example/v1","revision":"r1","role":"embedding",
            "modalities":["text"],"space_id":"example/1","default_channel":"text",{extra}
            "languages":["pt"],"license":{{"spdx":"MIT","status":"allowed",
            "license_file":"LICENSE","notice_file":"NOTICE","upstream_url":null,
            "use_policy_note":null}},"components":[]}}"#
        )
    }

    fn read_manifest(extra: &str) -> Result<ModelManifest, serde_json::Error> {
        serde_json::from_str(&manifest_json(extra))
    }

    // SPEC-0005-R35
    #[test]
    fn a_manifest_reads_the_usual_cosine_range() {
        let absent = read_manifest("").expect("without the field");
        assert_eq!(absent.usual_cosine_range, None);
        let null = read_manifest(r#""usual_cosine_range":null,"#).expect("null");
        assert_eq!(null.usual_cosine_range, None);
        for (text, value) in [("0.2", 0.2), ("2", 2.0), ("1e-9", 1e-9)] {
            let manifest = read_manifest(&format!(r#""usual_cosine_range":{text},"#))
                .expect("inside the range");
            assert_eq!(manifest.usual_cosine_range, Some(value));
            let written = serde_json::to_string(&manifest).expect("serialize");
            let again: ModelManifest = serde_json::from_str(&written).expect("reparse");
            assert_eq!(again, manifest);
        }
        // A build before the field refuses it, so it is never written empty.
        let written = serde_json::to_string(&absent).expect("serialize");
        assert!(!written.contains("usual_cosine_range"));
    }

    // SPEC-0005-R35
    #[test]
    fn a_usual_cosine_range_outside_its_range_is_refused() {
        for bad in ["0", "0.0", "-0.2", "2.000001", "1e300", "1e400", "\"0.2\""] {
            let result = read_manifest(&format!(r#""usual_cosine_range":{bad},"#));
            assert!(result.is_err(), "{bad} was accepted");
        }
    }

    // SPEC-0005-R35, SPEC-0005-R7
    #[test]
    fn the_usual_cosine_range_is_no_part_of_the_vector_space() {
        let without = read_manifest("").expect("without the field");
        let mut with = read_manifest(r#""usual_cosine_range":0.2,"#).expect("with the field");
        with.usual_cosine_range = None;
        assert_eq!(with, without, "the field changes nothing else");
        // The space key is made of these members and of no other.
        let recipe = descriptor(ModelRole::Embedding, Some("pg-v1"))
            .space_recipe(1)
            .expect("recipe");
        let value = serde_json::to_value(recipe).expect("serialize");
        let mut members: Vec<&str> = value
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        members.sort_unstable();
        assert_eq!(
            members,
            [
                "dimension",
                "image_preprocessing",
                "input_recipe_version",
                "model_id",
                "parity_group",
                "revision",
                "space_id",
                "tokenizer_revision",
            ]
        );
    }

    // SPEC-0005-R9
    #[test]
    fn infer_errors_contain_no_sentinels() {
        const TEXT: &str = "private-document-token";
        const PATH: &str = "C:\\Users\\someone\\Documents\\secret.txt";
        let errors = [
            InferError::ManifestInvalid {
                reason: ManifestViolation::Identifier,
                field: "id",
            },
            InferError::InvalidAssetPath,
            InferError::LicenseRejected { spdx: "MIT".into() },
            InferError::MissingAsset {
                kind: AssetKind::ModelWeights,
            },
            InferError::ChecksumMismatch {
                kind: AssetKind::Tokenizer,
            },
            InferError::ComponentNotFound { component: "text" },
            InferError::NoCompatibleVariant {
                provider: ProviderKind::Cpu,
            },
            InferError::InvalidTruncationDimension { requested: 256 },
            InferError::ProviderUnavailable {
                provider: ProviderKind::OpenVino,
            },
            InferError::ParityFailed {
                provider: ProviderKind::Cpu,
                measured: 0.5,
                required: 0.99,
            },
            InferError::Tokenizer {
                kind: TokenizerErrorKind::Encode,
            },
            InferError::InvalidImage {
                reason: ImageErrorReason::Malformed,
            },
            InferError::ShapeMismatch {
                expected: "2".into(),
                got: "3".into(),
            },
            InferError::NonFiniteOutput,
            InferError::Runtime {
                provider: ProviderKind::Cpu,
                code: 1,
            },
            InferError::Cancelled,
            InferError::Io(std::io::ErrorKind::NotFound),
        ];
        // The error type has no variant that carries text, paths, or names.
        assert_eq!(errors.len(), 17);
        for error in &errors {
            let display = format!("{error}");
            let debug = format!("{error:?}");
            for banned in [TEXT, PATH, "someone", "secret.txt"] {
                assert!(!display.contains(banned), "display leaked {banned}");
                assert!(!debug.contains(banned), "debug leaked {banned}");
            }
        }
    }

    #[test]
    fn cancel_token_is_shared_and_idempotent() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!token.is_cancelled());
        clone.cancel();
        assert!(token.is_cancelled());
        token.cancel();
        assert!(clone.is_cancelled());
    }
}
