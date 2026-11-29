//! Seeky search: query parsing, candidate generation, fusion, ranking, and
//! snippets.
//!
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and 4.4).

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("storage error: {0}")]
    Storage(#[from] seeky_store::Error),
    #[error("internal error: {0}")]
    Internal(String),
}

impl Error {
    /// The storage failure behind this error.
    ///
    /// An internal search failure has no storage analogue (SPEC-0006-R12
    /// forbids a free-text store error), so it reports a corrupt database
    /// component rather than inventing a message.
    pub fn into_storage(self) -> seeky_store::Error {
        match self {
            Self::Storage(error) => error,
            Self::Internal(_) => seeky_store::Error::Corrupt {
                component: seeky_core::StoreComponent::Database,
            },
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

mod search;
pub use search::{SearchParameters, SearchResult, search, search_with_store};
pub use seeky_core::SearchHit;
