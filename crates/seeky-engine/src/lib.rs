//! Seeky engine: the `Engine` facade over roots, scanning, watching, indexing
//! orchestration, health, and status.
//!
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and 4.4).

mod analyzer;
mod capability;
mod chunker;
mod class_change;
mod config_snapshot;
mod diagnostics;
mod engine;
mod exclusions;
pub mod extraction;
mod generations;
mod health;
mod history;
mod indexer;
pub mod indexing;
mod installations;
mod meaning;
mod measurement;
mod ocr_proof;
mod preview;
mod provider;
mod rebuild;
pub mod rerank;
mod session;
mod shutdown;
mod store_checks;
mod text_model_use;
mod watcher;

pub use analyzer::{ANALYZER_POLICY_ENV, resolve_policy};
pub use capability::{
    DefaultSetPlan, DefaultSetRow, DefaultSetSkipped, OptionalPack, ProvisionStatusSource,
    ProvisioningLink, lexical_first_capabilities, notices_from_embedded,
    optional_packs_from_embedded, optional_packs_of,
};
pub use chunker::{PROFILE_ENV, resolve_plan};
pub use config_snapshot::EngineConfigSnapshot;
pub use engine::{
    ASSET_MODEL, ASSET_RUNTIME, ASSET_WEBGPU, Engine, EngineConfig, EngineError, EngineEvents,
    GpuDevicePreferences, MakeRegistry, MeasureProviders, OcrUpdate, ResolvedEngineConfig,
    StandIns, TestWatchError, TestWatchEvent, pdfium_library_name,
};
pub use exclusions::{
    ExclusionChange, ExclusionPreview, ExclusionRefusal, Exclusions, ExclusionsSaved,
    FolderExclusions, RefusedExclusion,
};
pub use history::{SearchHistoryEntry, SearchHistoryId};
pub use measurement::IndexedFile;
pub use ocr_proof::OpenOcrPack;
pub use provider::{MAX_RETAINED_PROVIDER_EVENTS, ProviderSettings};
pub use rebuild::RebuildFailure;
pub use rerank::{
    PackLoad, RegistryRerankLoader, RerankAbsence, RerankFailure, RerankPackConfig,
    RerankPackLoader, RerankStatus, RerankerCache,
};
// The indexing and provider values the desktop's §4.8.1 projections return are
// re-exported here so the shell names them through `seeky-engine` and never
// depends on `seeky-core` directly (deny.toml's wrapper matrix).
pub use seeky_core::{
    Backend, BenchmarkComponentKind, BenchmarkWinner, CandidateDepths, CapabilityFailure,
    CapabilityKind, CapabilityState, ComponentBenchmarkResult, ComponentRole,
    ComponentRoutingEntry, ComponentStatus, Counts, CpuStandIn, DEFAULT_PREVIEW_CONTEXT_MAX_BYTES,
    DEFAULT_PREVIEW_SOURCE_MAX_BYTES, DegradeReason, DeliveryStage, DependencyLicense, DepthReport,
    DocId, DocumentView, Emission, EngineInfo, EngineStatus, FileSignature, FilterApplication,
    FilterKind, FilterMode, FilterReport, FilterSupport, FolderFilter, GovernorMode,
    GovernorStatus, GpuInfo, GpuVendor, HardwareProfile, HealthIssue, HealthIssueDomain,
    HealthIssueKind, HitSnippet, HitUnit, HitWhy, HitWord, IndexHealth, IndexProgress, IndexStatus,
    IndexSummary, IndexerEvent, IndexerEventReceiver, MAX_PREVIEW_CONTEXT_BYTES,
    MAX_PREVIEW_SOURCE_BYTES, MIN_PREVIEW_SOURCE_BYTES, Mark, MeasurementTable, MetadataFilter,
    MissingMeaning, ModelIdentity, NoTextReason, NormalizedRect, OfficeDocBlock, OfficeSheet,
    OfficeSheetRow, OfficeSlide, OfficeSlideItem, OfficeTextRun, PREVIEW_MAX_PIXELS,
    PREVIEW_MAX_WIDTH, PREVIEW_MIN_WIDTH, PROVIDER_DIAGNOSTICS_SCHEMA_VERSION, PreviewHtml,
    PreviewInfo, PreviewKind, PreviewOffice, PreviewPage, PreviewPageHighlights, PreviewSource,
    ProbeCompleteness, ProbeField, ProviderAvailability, ProviderBenchmarkReport,
    ProviderDiagnostics, ProviderEvent, ProviderEventSink, ProviderId, ProviderKind,
    ProviderPolicy, ProviderRefusal, ProviderState, ProvisionCapabilities, QueryCacheConfig,
    QueryEmbeddingProbe, QueryEmbeddingTiming, QueryWord, RANKING_CONFIG_VERSION, RankedOutcome,
    RankingConfig, RankingDiagnostics, RankingEvent, RankingStage, RefusalScope, ReindexScope,
    Root, RootCoverage, RootId, SearchHit, SearchMode, SearchOptions, SearchOutcome, SearchRequest,
    SearchResponse, SearchSessionOptions, SearchStage, SearchTelemetry, SearchUpdate,
    SequencedProviderEventSink, SessionId, StageTiming, StoreComponent, StoreError, Supersession,
    TextContextWindow, ThirdPartyNotices, Workload, fold,
};
pub use seeky_provision::{
    AssetRepair, ProvisionEvent, ProvisionEventSink, ProvisionSnapshot, RepairOutcome,
    SemanticParity,
};
// WP-3.9: the shell and the engine tests name the analyzer route through
// `seeky-engine`, so they never depend on `seeky-store` directly.
pub use seeky_store::{AnalyzerLanguage, AnalyzerPolicy, AnalyzerRouting};
// SPEC-0017-R7: the startup record names the store schema an open engine
// runs on (an open migrates to it or refuses a newer one) and the ONNX
// Runtime binding.
pub use seeky_infer::ORT_LABEL;
pub use seeky_search::PIPELINE_VERSION;
// SPEC-0003: what `seeky-bench` needs to fit the score, which it computes with
// the functions of the pipeline.
pub use seeky_search::score::measure::{
    CandidateInput, ConceptInput, Replay, ScoreInput, ScoreMeasurement, holds_one_more_word,
};
pub use seeky_search::score::{Meaning, Rarity, with_reranker};
pub use seeky_store::DerivedSet;
pub use seeky_store::LATEST_SCHEMA_VERSION as STORE_SCHEMA_VERSION;
pub use session::{
    SearchPoll, SearchSession, SessionError, SessionFailure, SessionFailureCause, SessionMessage,
    SessionOutcome,
};

#[doc(hidden)]
pub use generations::disable_backfill_for_test;

pub type Error = EngineError;
pub type Result<T> = std::result::Result<T, EngineError>;

#[cfg(any(test, feature = "hw-tests"))]
#[doc(hidden)]
pub mod test_model;
