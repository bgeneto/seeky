//! Seeky search: query parsing, candidate generation, ranking, and snippets.
//!
//! First-stage retrieval goes only through the `seeky-core` index traits, so
//! this crate depends on neither SQLite nor `seeky-store` (SPEC-0006-R20).
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and
//! 4.4).
//!
//! The retrieval path is composed of the stage modules of SPEC-0010 §4.1:
//! `query/` analyzes, `retrieve/` runs the first-stage retrievers, `score/`
//! gives each candidate its one score and orders them, `document/` joins copies,
//! groups, and dedupes, `rerank.rs` and `diversity.rs` are the later-stage
//! seams, and `pipeline.rs` is the only place that knows the stage order.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("storage error: {0}")]
    Storage(#[from] seeky_core::StoreError),
    #[error("index error: {0}")]
    Index(#[from] seeky_core::IndexError),
    #[error("internal error: {0}")]
    Internal(String),
}

impl Error {
    /// The storage failure behind this error.
    ///
    /// An internal search failure has no storage analogue (SPEC-0006-R12
    /// forbids a free-text store error), so it reports a corrupt database
    /// component rather than inventing a message.
    pub fn into_storage(self) -> seeky_core::StoreError {
        match self {
            Self::Storage(error) => error,
            Self::Index(error) => seeky_core::StoreError::Index(error),
            Self::Internal(_) => seeky_core::StoreError::Corrupt {
                component: seeky_core::StoreComponent::Database,
            },
        }
    }
}

/// Typed ranking-pipeline failure (SPEC-0010 §4.4).
///
/// There is no free-text catch-all: every failure names its cause (R56).
#[derive(Debug, thiserror::Error)]
pub enum RankingError {
    /// The configuration is outside its documented range; nothing was read.
    #[error(transparent)]
    InvalidConfig(#[from] seeky_core::RankingConfigError),
    /// An inline query filter could not be parsed.
    #[error("invalid query filter: {kind:?}")]
    InvalidQueryFilter {
        /// Predicate family the fragment claimed.
        kind: seeky_core::FilterKind,
    },
    /// A backend returned a non-finite score, which violates its contract.
    #[error("non-finite score from {retriever}")]
    NonFiniteScore {
        /// Stage or retriever that produced it.
        retriever: &'static str,
    },
    /// The request was cancelled; no partial result is returned.
    #[error("cancelled")]
    Cancelled,
    /// A first-stage index failed.
    #[error("index error: {0}")]
    Index(#[from] seeky_core::IndexError),
    /// Hydration or another store read failed.
    #[error("store error: {0}")]
    Store(#[from] seeky_core::StoreError),
    /// The snippet engine returned a typed per-pass failure (SPEC-0011 §4.5).
    #[error("snippet error: {0}")]
    Snippet(#[from] seeky_core::SnippetError),
}

impl RankingError {
    /// A read that the store stopped because its search was cancelled is a
    /// cancellation, not a failed index or store (SPEC-0006-R78).
    pub(crate) fn of_a_stopped_read(self) -> Self {
        use seeky_core::{IndexError, StoreError};
        match self {
            Self::Index(IndexError::Cancelled)
            | Self::Store(StoreError::Cancelled | StoreError::Index(IndexError::Cancelled)) => {
                Self::Cancelled
            }
            other => other,
        }
    }
}

impl From<RankingError> for Error {
    fn from(error: RankingError) -> Self {
        match error {
            RankingError::Index(error) => Self::Index(error),
            RankingError::Store(error) => Self::Storage(error),
            other => Self::Internal(other.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The version of the order that this pipeline gives (SPEC-0002-R4, ADR-0105).
///
/// Raise it in each commit that changes the order of the results for any
/// index, also when the golden files do not show the change. The same commit
/// captures the golden files again and names the decision behind the change.
/// A record of `seeky-bench` carries this number, so that two builds with
/// different orders never look like one.
///
/// Version 3 is the first order of the application in the golden files. The
/// numbers before it belong to the pipeline of the prototype. What each version
/// changed stands in `docs/benchmarks/decisions.md`.
pub const PIPELINE_VERSION: u32 = 16;

mod diversity;
mod document;
mod outcome;
mod pipeline;
pub mod progressive;
mod query;
mod rerank;
mod retrieve;
pub mod score;
mod snippet;

pub use diversity::{DiversityInput, DiversityOutcome, SimilarityUsed, diversify};
pub use document::Candidate as PassageCandidate;
pub use document::length as length_bias;
pub use document::{
    Candidate, CollapseOutcome, CollapseReason, CollapseReport, DedupeOutcome, DocumentGroup,
    DocumentLayerReport, DuplicateCluster, LengthBiasReport, LengthBucketRow, collapse_documents,
    dedupe_passages, down_weight_boilerplate,
};
pub use outcome::{HitSources, RankingOutcome, SearchResult};
pub use pipeline::{
    BlockingPass, RefinedState, SearchParameters, finish_blocking_pass,
    search_reranked_from_refined, search_until_reranked_in, search_with_ranking,
    search_with_ranking_in, search_with_ranking_layered_in, search_with_ranking_progressive_in,
    search_with_ranking_reranked, search_with_ranking_reranked_in,
};
pub use progressive::{
    DenseQuery, DenseQuerySource, EmissionObserver, EmissionPayload, NoDenseQuery,
    ProgressiveOptions, RefinedHandoffSink, search_progressive,
};
pub use query::{
    FolderNames, QueryEnvironment, analyze, analyze_typing, phrase_matches, semantic_query,
    try_analyze,
};
pub use rerank::{
    Pair, PassClock, RerankCache, RerankReport, RerankRequest, RerankTime, RerankWiring,
    confident_filename_skip, run as run_rerank, select_pairs,
};
pub use retrieve::{FirstStage, IndexState, Unanswered};
pub use seeky_core::SearchHit;
pub use snippet::{
    BatchOutcome, ExtractOptions, ExtractOutcome, HEURISTIC_VERSION, HeuristicScorer, PassageInput,
    SnippetClock, SnippetPassClock, SnippetReport, SnippetWiring, extract, extract_many,
};
