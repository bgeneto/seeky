//! Seeky search: query parsing, candidate generation, fusion, ranking, and
//! snippets.
//!
//! First-stage retrieval goes only through the `seeky-core` index traits, so
//! this crate depends on neither SQLite nor `seeky-store` (SPEC-0006-R20).
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and
//! 4.4).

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

pub type Result<T> = std::result::Result<T, Error>;

mod search;
pub use search::{
    FirstStage, SearchParameters, SearchResult, fuse_tagged_rankings, search, search_first_stage,
};
pub use seeky_core::SearchHit;
