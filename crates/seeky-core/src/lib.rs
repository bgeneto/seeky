//! Seeky core: domain types and IDs, configuration types, shared error types,
//! and subsystem traits.
//!
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and 4.4).

mod concepts;
mod cpu;
mod environment;
mod evaluation;
mod extraction;
pub mod function_words;
mod indexing;
mod infer;
mod marks;
mod normalize;
mod notice;
mod number;
mod ocr;
mod passage;
mod preview;
mod provider;
mod provision;
mod ranking;
mod reconcile;
mod session;
mod snippet;
mod storage;
pub use concepts::{Concept, ConceptKind, MAX_CONCEPTS, WordStart, pieces};
pub use cpu::{
    CoreChoice, CpuTopology, LogicalCpu, ThreadPlacement, ThreadPlacer, ThreadPlan, ThreadQuality,
    thread_plan,
};
pub use environment::{development_variable, measurement_variable};
pub use evaluation::{
    CandidateDepths, DeliveryStage, DepthReport, DocumentMetadata, FilterApplication, FilterKind,
    FilterMode, FilterReport, FilterSupport, FilterValidationError, FolderFilter, InlineFilter,
    MetadataFilter, ModelIdentity, QueryEmbeddingProbe, QueryEmbeddingTiming, ResolvedFilter,
    SearchMode, SearchOptions, SearchOutcome, SearchStage, SearchTelemetry, StageTiming,
    document_matches,
};
pub use extraction::{
    Block, BlockKind, Chunk, ChunkRecipe, ChunkSource, ChunkStats, Coverage, DATA_EXTENSIONS,
    DocumentFormat, EstimatorId, ExtensionEntry, ExtractError, ExtractInput, ExtractLimits,
    ExtractRecipe, ExtractedDocument, ExtractionService, ExtractionStats, Extractor, FileClass,
    HeadingRef, ImageOcrFilterConfig, LanguageGuess, LanguageIdentifier, OcrPageRecord,
    OcrProvenance, ParseStage, PartialInfo, PartialReason, RecipeVersions, SUPPORTED_EXTENSIONS,
    TIFF_EXTENSIONS, TextSpan, classify_extension, is_data_extension, supported_formats,
};
pub use indexing::{
    BAND_BULK, BAND_OCR_BACKFILL, BAND_RECENT, BAND_RECONCILE, BAND_USER_OPEN, BAND_WATCHER,
    BatteryBehavior, CacheCounters, ChannelCoverage, GovernorCeilings, GovernorMode,
    GovernorStatus, IndexJob, IndexStatus, IndexerEvent, IndexerEventReceiver, JobBacklog,
    JobCounts, JobErrorKind, JobId, JobOutcome, JobState, JobTrigger, Lane, LaneActivity,
    LaneStatus, ModeChangeReason, NewJob, PartialReasonCount, PauseReason, PowerSource, Processor,
    RECENT_FILE_MS, ReconcileState, ReindexScope, RelPath, SMALL_FILE_BYTES, SkippedReasonCount,
    aged_priority, band_for_change,
};
pub use infer::{
    ActiveModelDescriptor, ArtifactFile, AssetKind, CancelToken, ChannelId, ColorSpace,
    ComponentIo, ComponentSpec, CpuStandIn, CpuStandInState, CrossEncoderReranker,
    CtcRecognizerSpec, DEFAULT_INDEXING_BATCH_SIZE, DEFAULT_INDEXING_BATCH_TOKENS, DbDetectorSpec,
    EncodedImageFormat, EpHints, EpSupplier, FallbackReason, GovernorHint, GreedyDecodeSpec,
    GreedyStrategy, INDEXING_BATCH_ENV, ImageErrorReason, ImageInput, ImageLayout,
    ImagePreprocessingSpec, InferError, InferEvent, InferEventSink, Interpolation, LicenseInfo,
    LicenseStatus, MODEL_MANIFEST_SCHEMA_VERSION, ManifestViolation, Metric, Modality,
    ModelManifest, ModelRole, ModelVariant, NoopEventSink, OcrComponentSpec, OcrEngine, OcrLine,
    OcrPageText, OcrStageTimings, OcrTier, OcrTranscriber, OcrTranscription, OutputActivation,
    PaddingSide, PairFormat, ParityMetric, ParitySpec, ParityThresholds, PoolingMode, Precision,
    PromptTemplates, ProviderId, ProviderKind, ProviderPolicy, RerankOptions, ResizePolicy,
    SessionConfig, ShapeMode, SpaceRecipe, SparseEncoder, SparseVector, TaggedVector, TensorDtype,
    TensorRole, TensorSpec, TextEmbedder, TokenizerErrorKind, TokenizerSpec, VisionEmbedder,
    Workload, indexing_batch_defaults,
};
pub use marks::{MAX_MARK_CHARS, MAX_MARKS, Mark, Marker, QueryWords};
pub use normalize::{MAX_HIGHLIGHT_RECTS, collapse_whitespace, fold, is_combining_mark, nfc};
pub use notice::{
    DependencyLicense, NoticeEntry, NoticeKind, THIRD_PARTY_NOTICES_FORMAT, ThirdPartyNotices,
};
pub use number::other_numbers;
pub use ocr::{
    OcrCapabilityIdentity, OcrFailure, OcrFileOutcome, OcrJobSummary, OcrPageOutcome,
    OcrUnavailableReason,
};
pub use passage::find_passage;
pub use preview::{
    DEFAULT_PREVIEW_CONTEXT_MAX_BYTES, DEFAULT_PREVIEW_SOURCE_MAX_BYTES, MAX_PREVIEW_CONTEXT_BYTES,
    MAX_PREVIEW_SOURCE_BYTES, MIN_PREVIEW_CONTEXT_BYTES, MIN_PREVIEW_SOURCE_BYTES, NormalizedRect,
    OfficeDocBlock, OfficeSheet, OfficeSheetRow, OfficeSlide, OfficeSlideItem, OfficeTextRun,
    PREVIEW_MAX_PIXELS, PREVIEW_MAX_WIDTH, PREVIEW_MIN_WIDTH, PreviewHtml, PreviewInfo,
    PreviewKind, PreviewOffice, PreviewPage, PreviewPageHighlights, PreviewSource,
    TextContextWindow,
};
pub use provider::{
    Arch, BenchmarkComponentKind, BenchmarkWinner, ComponentBenchmarkResult, ComponentRole,
    ComponentRoutingEntry, ComponentStatus, CpuInfo, EmbedderWorkloadWinners, EnergySample,
    GpuInfo, GpuVendor, HardwareProfile, MEASUREMENT_SCHEMA_VERSION, MeasurementEnvironment,
    MeasurementTable, MetricSpread, NoopProviderEventSink, NpuInfo, NpuVendor, Os,
    PROVIDER_DIAGNOSTICS_SCHEMA_VERSION, PowerState, ProbeCompleteness, ProbeField, ProbeTiming,
    ProviderAvailability, ProviderBenchmarkReport, ProviderDiagnostics, ProviderEvent,
    ProviderEventSink, ProviderRefusal, ProviderState, RefusalScope, Selection, SelectionInputs,
    SequencedProviderEventSink, WorkloadMeasurement, WorkloadMetric, judge_provider_speed,
    select_provider, select_with, summarize_provider_benchmark,
};
pub use provision::{
    ASSET_MANIFEST_SCHEMA_VERSION, AssetClass, AssetEntry, AssetFile, AssetId, AssetLicense,
    AssetManifest, CapabilityFailure, CapabilityKind, CapabilityState, CpuIsaLevel, FileRole,
    HardwareReq, PlatformArch, PlatformOs, PlatformReq, ProvisionCapabilities, RootCoverage,
    coverage_ratio, sha256_from_hex, sha256_hex,
};
pub use ranking::{
    CosineRange, DateLocale, DedupeConfig, DedupeReport, DegradeReason, DocumentConfig, Emission,
    FilterFragment, LengthConfig, MaxStage, QueryAnalysis, QueryClass, QueryClassRules,
    QueryConfig, QueryRule, RANKING_CONFIG_VERSION, RERANK_PAIR_FLOOR, RankedHit, RankedOutcome,
    RankingCandidateDepths, RankingConfig, RankingConfigError, RankingDiagnostics, RankingEvent,
    RankingStage, RerankConfig, RerankOutcome, ResultScore, RetrieverRank, S6_RERANK_BUDGET_MS,
    ScoreConfig, ScoreDiagnostics, SkipReason, SnippetConfig, StageBudget, StageEvent, StageSwitch,
    TypedFilter, sha256_hex_bytes,
};
pub use reconcile::{ReconcileFile, ReconcileReport};
use serde::Serialize;
pub use session::{
    HitSnippet, HitWhy, HitWord, MissingMeaning, QueryCacheConfig, QueryWord, Reasons,
    SearchSessionOptions, SearchUpdate, SessionId, Supersession,
};
pub use snippet::{
    Highlight, HighlightKind, PassageSpan, Snippet, SnippetEngineKind, SnippetError,
    SnippetOptions, SnippetQuery, SnippetRequest, SnippetScorer, SnippetScorerId, SnippetStrategy,
};
use std::time::{SystemTime, UNIX_EPOCH};
pub use storage::{
    BackendChoice, BackendDescriptor, Bm25Parameters, BooleanExpr, COPIES_NAMED, ChangeSeq,
    ChunkContext, CopyGroup, DedupeHydration, DocumentDigest, EntityKind, FileChange, FileId,
    FileSet, FilenameIndex, FilenameIndexWriter, FilenameQuery, FilenameScoring,
    GenerationConflict, GenerationId, GenerationRecipe, GenerationState, Hydration, IndexError,
    IndexKind, LexicalAnswer, LexicalIndex, LexicalIndexWriter, LexicalQuery, Locator, NameAnswer,
    NameCounts, NameEvidence, NameHit, PassageChange, PassageDigest, PassageId, QueryVector,
    RankingTag, RetrieverKind, Scored, StorageEvent, StoreComponent, StoreError, TextCounts,
    TextEvidence, UnavailableReason, UnitFilter, UnitPlace, UnitRef, VectorChange, VectorChoice,
    VectorIndex, VectorIndexWriter, VectorSpace, VisualUnit, VisualUnitId, VisualUnitKind,
    WordPassage, path_quality_cmp,
};

pub type RootId = String;
pub type DocId = String;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unknown backend: {0}")]
    UnknownBackend(String),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Auto,
    Cpu,
    /// ONNX Runtime's native WebGPU execution provider (SPEC-0012 R39+).
    WebGpu,
    Npu,
}

impl Backend {
    pub fn parse(value: &str) -> Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "cpu" => Ok(Self::Cpu),
            "webgpu" | "gpu" => Ok(Self::WebGpu),
            "npu" => Ok(Self::Npu),
            other => Err(Error::UnknownBackend(other.to_string())),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Cpu => "CPU",
            Self::WebGpu => "WebGPU",
            Self::Npu => "NPU",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Root {
    pub id: String,
    pub path: String,
    pub documents: i64,
    pub watch_enabled: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Counts {
    pub documents: i64,
    pub chunks: i64,
    pub roots: i64,
    pub embeddings: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct DocumentView {
    pub id: String,
    pub title: String,
    pub path: String,
    pub ext: String,
    pub size: i64,
    pub modified: i64,
    pub content: String,
    /// Persisted extraction coverage of this file (ADR-0058 decision 9).
    /// Omitted when the store has no row, which is the legacy complete case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<Coverage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileSignature {
    pub size: i64,
    pub modified_ns: i64,
}

impl FileSignature {
    pub fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        let modified_ns = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        Self {
            size: metadata.len() as i64,
            modified_ns,
        }
    }

    /// Modified time truncated to the whole second the PoC used for ordering
    /// and for the unchanged check.
    ///
    /// Reconcile compares whole seconds, not nanoseconds, so sub-second
    /// timestamp noise from a copy, a checkout, or a coarse filesystem does not
    /// re-index a file whose content did not change (WP-3.6).
    #[must_use]
    pub fn modified_secs(&self) -> i64 {
        self.modified_ns.div_euclid(1_000_000_000)
    }

    /// Whether the size and the whole-second mtime match.
    ///
    /// This is the reconcile skip rule; the fast lane's replay guard still uses
    /// exact equality, so a watcher-observed sub-second change is not lost.
    #[must_use]
    pub fn same_whole_second(&self, other: &Self) -> bool {
        self.size == other.size && self.modified_secs() == other.modified_secs()
    }
}

/// What a hit stands for when it is not a passage (SPEC-0002-R71).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HitUnit {
    /// A file without text, found by its name.
    File,
}

/// Why a file has no text: the closed list of SPEC-0002-R71, by the table of
/// SPEC-0002 section 10.5.10.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoTextReason {
    /// The file holds no text.
    Empty,
    /// The picture is too small to hold text.
    PictureTooSmall,
    /// The text is in pictures that are not recognized yet, or not all of them.
    NotRecognized,
    /// Recognition ended and found no text.
    NoTextFound,
    /// Recognition failed.
    RecognitionFailed,
    /// The file is protected by a password.
    Password,
    /// The file is over a limit of size, memory, or time.
    TooLarge,
    /// The file is malformed.
    Damaged,
    /// The type or the content is not supported.
    Unsupported,
    /// The file could not be read for another reason.
    NotRead,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchHit {
    /// The passage of the hit; 0 for a file without text.
    pub chunk_id: i64,
    pub doc_id: String,
    pub title: String,
    pub path: String,
    pub ext: String,
    pub snippet: String,
    pub score: f64,
    pub page: Option<i64>,
    pub start: i64,
    pub end: i64,
    /// Optional additive flag for a partially indexed source (ADR-0058). It is
    /// omitted from the v1 payload when false.
    #[serde(skip_serializing_if = "is_false")]
    pub partial: bool,
    /// Why the source is partially indexed (ADR-0058). It is omitted from the
    /// v1 payload when the hit is complete.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partial_reason: Option<PartialReason>,
    pub matched: Vec<String>,
    /// `file` for a file without text; left out for a passage, which then
    /// serializes as before (SPEC-0002-R71).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<HitUnit>,
    /// Why the file has no text; left out for a passage, and when indexing
    /// recorded nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_text: Option<NoTextReason>,
    /// The other files with the same text; left out when there is none
    /// (SPEC-0002-R73).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copies: Option<HitCopies>,
}

/// The other files with the text of a result that the same search may return
/// (SPEC-0002-R73).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HitCopies {
    /// How many there are.
    pub count: usize,
    /// At most [`COPIES_NAMED`] of them, in the order of SPEC-0010-R76.
    pub files: Vec<HitCopy>,
}

/// One of them: the fields of a hit that say which file it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HitCopy {
    pub doc_id: String,
    pub path: String,
}

const fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, Serialize)]
pub struct IndexProgress {
    pub phase: String,
    pub current: usize,
    pub total: usize,
    pub file: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct IndexSummary {
    pub scanned: usize,
    pub files: usize,
    pub chunks: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub errors: usize,
    pub removed: usize,
    pub cancelled: bool,
    pub details: Vec<String>,
}

/// The in-memory health the Folders panel, the status bar, and Diagnostics
/// read (SPEC-0014-R36, ADR-0092).
///
/// It carries typed facts only: counts, timestamps, and [`HealthIssue`]s. Raw
/// engine messages never cross into it, so no translated copy can echo one.
#[derive(Clone, Debug, Default, Serialize)]
pub struct IndexHealth {
    pub indexing: bool,
    pub watching: bool,
    pub watched_roots: usize,
    pub pending: usize,
    pub last_indexed_at: Option<i64>,
    pub current_file: Option<String>,
    pub skipped: usize,
    /// Failures of the last index run only; watcher occurrences never count.
    pub errors: usize,
    /// Open issues, deduplicated by `(domain, root_id, kind)` and bounded.
    pub issues: Vec<HealthIssue>,
}

/// Which part of the engine an issue belongs to (ADR-0092).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthIssueDomain {
    /// Live updates: the filesystem watcher. The index stays correct.
    Watcher,
    /// An index run or the store behind it.
    Indexing,
}

/// The typed reason of a [`HealthIssue`] (ADR-0092).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthIssueKind {
    /// Watching continues, but part of the root could not be watched.
    Partial,
    /// The root's watcher could not start or stopped.
    Unavailable,
    /// The OS watch limit was reached.
    ResourceLimit,
    /// An unexpected watcher failure.
    Internal,
    /// The last index run failed.
    IndexFailed,
    /// The last index run finished with file errors.
    IndexCompletedWithErrors,
    /// Applying watched changes to the store failed.
    StoreFailed,
    /// The index database has damaged pages; indexing stopped for this run
    /// (SPEC-0007-R64, ADR-0096).
    DatabaseDamaged,
    /// A saved list of exclusions cannot be read, so its folder takes in
    /// nothing new (SPEC-0007-R70, ADR-0101). Without a root it is the list of
    /// patterns, which holds for every folder.
    ExclusionsUnreadable,
}

/// One open issue (ADR-0092). The root path is for the UI and Diagnostics
/// only; logs carry the root id, never the path (SPEC-0017-R4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HealthIssue {
    pub domain: HealthIssueDomain,
    pub kind: HealthIssueKind,
    pub root_id: Option<String>,
    pub root_path: Option<String>,
    pub occurrences: u32,
    pub first_at_unix_s: i64,
    pub last_at_unix_s: i64,
    /// When the engine retries automatically, if it does.
    pub retry_at_unix_s: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineInfo {
    pub backend: String,
    pub model: String,
    pub device: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineStatus {
    pub roots: Vec<Root>,
    pub counts: Counts,
    pub backend: String,
    pub backend_label: String,
    pub available_backends: Vec<String>,
    pub engine: Option<EngineInfo>,
    pub model_root: Option<String>,
    pub npu_model: String,
    pub pdfium: String,
    pub db_path: String,
    pub model_ready: bool,
    pub health: IndexHealth,
}

#[derive(Clone, Debug, Default)]
pub struct SearchRequest {
    pub query: String,
    pub limit: Option<usize>,
    /// Distance of the caller from UTC in minutes, positive to the east
    /// (SPEC-0002-R72). A day in the query begins at midnight of this offset;
    /// without one it begins at midnight UTC.
    pub utc_offset_minutes: Option<i32>,
    /// The person is still writing the last word of the query
    /// (SPEC-0002-R75); only then is that word searched by its start.
    pub typing: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchResponse {
    pub hits: Vec<SearchHit>,
    pub backend: String,
    pub semantic_used: bool,
    pub took_ms: u64,
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_for_a_passage_serializes_as_before() {
        // SPEC-0002-R71
        let passage = SearchHit {
            chunk_id: 7,
            doc_id: "doc-7".into(),
            title: "contrato".into(),
            path: "C:/corpus/contrato.pdf".into(),
            ext: "pdf".into(),
            snippet: "o contrato".into(),
            score: 0.5,
            page: Some(2),
            start: 10,
            end: 20,
            partial: false,
            partial_reason: None,
            matched: vec!["bm25".into()],
            unit: None,
            no_text: None,
            copies: None,
        };
        assert_eq!(
            serde_json::to_string(&passage).expect("serialize"),
            concat!(
                r#"{"chunk_id":7,"doc_id":"doc-7","title":"contrato","#,
                r#""path":"C:/corpus/contrato.pdf","ext":"pdf","snippet":"o contrato","#,
                r#""score":0.5,"page":2,"start":10,"end":20,"matched":["bm25"]}"#
            )
        );
        let file = SearchHit {
            unit: Some(HitUnit::File),
            no_text: Some(NoTextReason::PictureTooSmall),
            ..passage
        };
        let json = serde_json::to_string(&file).expect("serialize");
        assert!(
            json.ends_with(r#""unit":"file","no_text":"picture_too_small"}"#),
            "{json}"
        );
    }

    #[test]
    fn a_hit_without_copies_serializes_as_before() {
        // SPEC-0002-R73
        let mut hit = SearchHit {
            chunk_id: 7,
            doc_id: "doc-7".into(),
            title: "contrato".into(),
            path: "C:/corpus/contrato.pdf".into(),
            ext: "pdf".into(),
            snippet: "o contrato".into(),
            score: 0.5,
            page: None,
            start: 10,
            end: 20,
            partial: false,
            partial_reason: None,
            matched: vec!["bm25".into()],
            unit: None,
            no_text: None,
            copies: None,
        };
        let without = serde_json::to_string(&hit).expect("serialize");
        assert_eq!(
            without,
            concat!(
                r#"{"chunk_id":7,"doc_id":"doc-7","title":"contrato","#,
                r#""path":"C:/corpus/contrato.pdf","ext":"pdf","snippet":"o contrato","#,
                r#""score":0.5,"page":null,"start":10,"end":20,"matched":["bm25"]}"#
            )
        );
        hit.copies = Some(HitCopies {
            count: 21,
            files: vec![HitCopy {
                doc_id: "doc-8".into(),
                path: "C:/corpus/copy/contrato.pdf".into(),
            }],
        });
        assert_eq!(
            serde_json::to_string(&hit).expect("serialize"),
            format!(
                "{},{}}}",
                &without[..without.len() - 1],
                concat!(
                    r#""copies":{"count":21,"files":[{"doc_id":"doc-8","#,
                    r#""path":"C:/corpus/copy/contrato.pdf"}]}"#
                )
            )
        );
    }

    // SPEC-0012-R45
    #[test]
    fn backend_parse_accepts_webgpu_and_rejects_cuda() {
        assert_eq!(Backend::parse("webgpu").expect("webgpu"), Backend::WebGpu);
        assert_eq!(Backend::parse("gpu").expect("gpu alias"), Backend::WebGpu);
        assert!(Backend::parse("cuda").is_err(), "CUDA is removed");
        assert_eq!(Backend::WebGpu.label(), "WebGPU");
    }

    // SPEC-0007-R27: reconcile skips a file whose size and whole-second mtime
    // are unchanged, even when sub-second timestamp noise differs.
    #[test]
    fn whole_second_signature_ignores_sub_second_noise() {
        let committed = FileSignature {
            size: 42,
            modified_ns: 1_700_000_000_100_000_000,
        };
        let observed = FileSignature {
            size: 42,
            modified_ns: 1_700_000_000_900_000_000,
        };
        assert_eq!(committed.modified_secs(), 1_700_000_000);
        assert!(committed.same_whole_second(&observed));

        let changed_size = FileSignature {
            size: 43,
            ..observed
        };
        assert!(!committed.same_whole_second(&changed_size));
        let changed_second = FileSignature {
            size: 42,
            modified_ns: 1_700_000_001_000_000_000,
        };
        assert!(!committed.same_whole_second(&changed_second));
    }
}
