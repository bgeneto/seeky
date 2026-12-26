//! Which indexes of a pass can answer, and which did not (SPEC-0010-R77,
//! ADR-0106 decision 3).
//!
//! An index that does not answer takes only its own hits away. The pass ranks
//! with the others and says which one is missing.

use crate::RankingError;
use seeky_core::{DegradeReason, Emission, RankingEvent, RankingStage, RetrieverKind, StoreError};

/// One index of the first stage, as a pass finds it.
pub enum IndexState<'a, I: ?Sized> {
    /// Nothing asks for it: the generation has no such index, or no model
    /// makes a query vector for it. Nothing is said about it.
    Off,
    /// It has to answer and cannot, with the typed cause.
    Unavailable(&'a StoreError),
    /// It can answer.
    Ready(&'a I),
}

// Derived `Clone` and `Copy` would ask the same of `I`.
impl<I: ?Sized> Clone for IndexState<'_, I> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<I: ?Sized> Copy for IndexState<'_, I> {}

impl<'a, I: ?Sized> IndexState<'a, I> {
    /// The index, when it can answer.
    #[must_use]
    pub fn ready(self) -> Option<&'a I> {
        match self {
            Self::Ready(index) => Some(index),
            Self::Off | Self::Unavailable(_) => None,
        }
    }
}

/// The one rule that tells the three states apart, for what a snapshot of the
/// store opens (SPEC-0006-R19). A generation without the instance gives
/// `Ok(None)`: nothing is missing. An instance that is invalid, is being built,
/// or cannot be opened gives an error: it is missing.
impl<'a, I: ?Sized> From<Result<Option<&'a I>, &'a StoreError>> for IndexState<'a, I> {
    fn from(opened: Result<Option<&'a I>, &'a StoreError>) -> Self {
        match opened {
            Ok(Some(index)) => Self::Ready(index),
            Ok(None) => Self::Off,
            Err(cause) => Self::Unavailable(cause),
        }
    }
}

/// The indexes of one pass that had to answer and did not.
#[derive(Clone, Debug, Default)]
pub struct Unanswered {
    lexical: Option<StoreError>,
    filename: Option<StoreError>,
    dense: Option<StoreError>,
}

impl Unanswered {
    /// Whether the index of this retriever did not answer.
    #[must_use]
    pub fn contains(&self, retriever: RetrieverKind) -> bool {
        match retriever {
            RetrieverKind::Lexical => self.lexical.is_some(),
            RetrieverKind::Filename => self.filename.is_some(),
            RetrieverKind::Dense => self.dense.is_some(),
        }
    }

    /// Whether every enabled index answered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lexical.is_none() && self.filename.is_none() && self.dense.is_none()
    }

    /// Notes that an index did not answer. The first cause goes to the log; it
    /// is typed and holds no query and no content (SPEC-0006-R13).
    pub(crate) fn record(&mut self, retriever: RetrieverKind, cause: &StoreError) {
        let slot = match retriever {
            RetrieverKind::Lexical => &mut self.lexical,
            RetrieverKind::Filename => &mut self.filename,
            RetrieverKind::Dense => &mut self.dense,
        };
        if slot.is_none() {
            tracing::warn!(index = ?retriever, %cause, "an index did not answer a search");
            *slot = Some(cause.clone());
        }
    }

    /// The answer of one retriever. An index or store error empties its own
    /// ranking only. Every other error stays one: a cancelled search stops,
    /// also when its read says so (SPEC-0006-R78), and a score that is not
    /// finite is a broken contract (R39).
    pub(crate) fn settle<T>(
        &mut self,
        retriever: RetrieverKind,
        answer: Result<Vec<T>, RankingError>,
    ) -> Result<Vec<T>, RankingError> {
        let cause = match answer.map_err(RankingError::of_a_stopped_read) {
            Err(RankingError::Index(error)) => StoreError::Index(error),
            Err(RankingError::Store(error)) => error,
            other => return other,
        };
        self.record(retriever, &cause);
        Ok(Vec::new())
    }

    /// Fails a search that no index answered, with the error of the first one
    /// that did not. A search that asked no index is not a failure.
    pub(crate) fn require_an_answer(&self, answered: bool) -> Result<(), RankingError> {
        let first = self
            .lexical
            .as_ref()
            .or(self.filename.as_ref())
            .or(self.dense.as_ref());
        match first {
            Some(StoreError::Index(error)) if !answered => Err(RankingError::Index(error.clone())),
            Some(error) if !answered => Err(RankingError::Store(error.clone())),
            _ => Ok(()),
        }
    }

    /// Adds one `Degraded` event for each index that the list of `emission`
    /// lacks. The Instant list asks no vectors.
    pub(crate) fn report(&self, emission: Emission, events: &mut Vec<RankingEvent>) {
        self.report_since(&Self::default(), emission, events);
    }

    /// Adds the events of the indexes that `before` did not have yet.
    pub(crate) fn report_since(
        &self,
        before: &Self,
        emission: Emission,
        events: &mut Vec<RankingEvent>,
    ) {
        let dense = self.dense.is_some() && emission != Emission::Instant;
        let missing = [
            (
                self.lexical.is_some() && before.lexical.is_none(),
                DegradeReason::NoLexical,
            ),
            (
                self.filename.is_some() && before.filename.is_none(),
                DegradeReason::NoNames,
            ),
            (dense && before.dense.is_none(), DegradeReason::NoVectors),
        ];
        events.extend(
            missing
                .into_iter()
                .filter(|(is_missing, _)| *is_missing)
                .map(|(_, reason)| RankingEvent::Degraded {
                    emission,
                    stage: RankingStage::Retrieve,
                    reason,
                }),
        );
    }
}
