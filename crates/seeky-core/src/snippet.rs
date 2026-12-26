//! Snippet contract types and the scorer seam (SPEC-0011 §4).
//!
//! This module is data plus one trait: it names no search, store, or inference
//! session type, so it keeps `seeky-core`'s `std` + `serde` + `thiserror`
//! dependency set (SPEC-0011-R22). `seeky-search` implements the pure engine
//! over these types, and a model-backed scorer enters only through
//! [`SnippetScorer`] (R1, R27).
//!
//! The unit rule is fixed here: a passage's span is recorded in **characters**
//! (SPEC-0008 `TextSpan`), while Rust slicing and the gold evidence spans of
//! SPEC-0004 are in **UTF-8 bytes**. [`Snippet::start_utf8`] and
//! [`Snippet::end_utf8`] are byte offsets into the canonical document text, on
//! character boundaries, produced by one conversion in `seeky-search`
//! (SPEC-0011-R33).

use crate::{ActiveModelDescriptor, CancelToken, InferError, Locator, ModelRole, QueryWords};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The passage's span as the index records it: CHARACTERS into the canonical
/// document text (SPEC-0008 `TextSpan`). Never bytes, never derived from the
/// query.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PassageSpan {
    /// Inclusive character offset.
    pub start_char: u32,
    /// Exclusive character offset.
    pub end_char: u32,
    /// SPEC-0006 locator; the engine carries it through unchanged (R21).
    pub locator: Locator,
}

/// What a snippet is chosen and marked for.
#[derive(Clone, Copy)]
pub struct SnippetQuery<'a> {
    /// NFC query text, original case, for a scorer that reads it with a model.
    pub text: &'a str,
    /// The words of the query as the full text searched them (SPEC-0010-R78).
    pub words: &'a QueryWords,
    /// The quoted phrases of the SPEC-0010 analysis.
    pub phrases: &'a [String],
}

/// The text of the query stays out of logs (SPEC-0017).
impl fmt::Debug for SnippetQuery<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SnippetQuery")
            .field("text_len", &self.text.len())
            .field("words", &self.words)
            .field("phrases", &self.phrases.len())
            .finish()
    }
}

/// One snippet request (SPEC-0011 §4.1).
///
/// Every input is caller-supplied: the engine performs no I/O, reads no file,
/// store, or index, and needs no model (R1).
#[derive(Clone, Copy, Debug)]
pub struct SnippetRequest<'a> {
    /// The query (§4.4).
    pub query: SnippetQuery<'a>,
    /// Canonical document text; the passage's character span indexes it.
    pub document_text: &'a str,
    /// The passage to dress.
    pub passage: &'a PassageSpan,
    /// Rank of the passage inside the result's shown passages.
    pub passage_rank: usize,
}

/// How a highlight relates to the form of a query word that it matched.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightKind {
    /// The window text equals the form letter for letter.
    Exact,
    /// The match is case- or diacritic-insensitive.
    Folded,
}

/// Byte offsets into [`Snippet::text`] (and, by construction, into
/// `document_text`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Highlight {
    /// Inclusive byte offset.
    pub start_utf8: u32,
    /// Exclusive byte offset.
    pub end_utf8: u32,
    /// Whether the match was exact or folded.
    pub kind: HighlightKind,
}

/// Which scorer actually produced a snippet.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnippetStrategy {
    /// The model-free heuristic baseline (the default).
    Heuristic,
    /// A bi-encoder challenger.
    BiEncoder,
    /// A cross-encoder challenger.
    CrossEncoder,
}

impl SnippetStrategy {
    /// Stable label for reports and diagnostics.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Heuristic => "heuristic",
            Self::BiEncoder => "bi_encoder",
            Self::CrossEncoder => "cross_encoder",
        }
    }
}

/// One selected snippet: an exact slice of the document plus its spans
/// (SPEC-0011-R2).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Snippet {
    /// Inclusive byte offset into `document_text`, on a character boundary.
    pub start_utf8: u32,
    /// Exclusive byte offset into `document_text`.
    pub end_utf8: u32,
    /// `== document_text[start_utf8..end_utf8]`, byte for byte (R2, R4).
    pub text: String,
    /// Sorted, non-overlapping matches fully inside `text` (R9).
    pub highlights: Vec<Highlight>,
    /// Text was cut before `start_utf8` (R5).
    pub leading_truncated: bool,
    /// Text was cut after `end_utf8` (R5).
    pub trailing_truncated: bool,
    /// The passage's locator, unchanged (R21).
    pub locator: Locator,
    /// Scorer that produced this snippet (R15, R26).
    pub strategy: SnippetStrategy,
}

/// Bounded work of one scorer call (SPEC-0011 §4.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SnippetOptions {
    /// `snippets.max_sentences_examined`: candidate sentences per result (R16).
    pub max_sentences: usize,
    /// Manifest `tokenizer.max_tokens` (a bi-encoder challenger, R25).
    pub max_tokens: usize,
    /// Call cap while `TextEmbedder::embed_query_batch` is missing (R25).
    pub query_batch_limit: usize,
}

/// Identity of the active scorer: a versioned heuristic, or a manifest model.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SnippetScorerId {
    /// The model-free baseline; implies no model and no session (R22, R23).
    Heuristic {
        /// Version of the heuristic scoring formula and its fold table.
        version: u16,
    },
    /// A model from the manifest (SPEC-0005 §4.2).
    ///
    /// Boxed so the identity enum stays one word wide; it is built once per
    /// scorer and never in a hot loop. Deref reaches the descriptor unchanged.
    Model(Box<ActiveModelDescriptor>),
}

/// Seam every snippet scorer implements (SPEC-0011-R22).
///
/// The engine hands at most [`SnippetOptions::max_sentences`] candidate
/// sentences and requires a finite vector aligned 1:1 with the input order; a
/// wrong length or a non-finite value is [`SnippetError::InvalidScorerOutput`]
/// at the call site and fails open to the heuristic (R26). Implementations must
/// poll `cancel` before a batch and stop (SPEC-0011-R17).
pub trait SnippetScorer: Send + Sync {
    /// Identity of this scorer.
    fn id(&self) -> &SnippetScorerId;

    /// Score candidate sentences; results stay in input order.
    ///
    /// # Errors
    ///
    /// [`InferError`] when the model cannot run or the request is cancelled.
    fn score_sentences(
        &self,
        query: &SnippetQuery<'_>,
        sentences: &[&str],
        options: SnippetOptions,
        cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError>;
}

/// Typed snippet failure (SPEC-0011 §4.5).
///
/// There is no catch-all variant. `MissingOffsets`, `OffsetsOutOfRange`, and
/// `NotCharBoundary` are per-result failures: that result carries no snippet and
/// the search succeeds (R18). `InvalidConfig` is a startup validation error
/// (R24); `InvalidScorerOutput` triggers the heuristic fallback (R26).
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SnippetError {
    /// The passage has no usable character span (or the text is empty).
    #[error("passage span missing")]
    MissingOffsets,
    /// The span is reversed or beyond the document's character count.
    #[error("passage span out of range")]
    OffsetsOutOfRange {
        /// Requested inclusive start.
        start: u32,
        /// Requested exclusive end.
        end: u32,
        /// Character count of the document text.
        chars: u32,
    },
    /// A mapped offset is not a character boundary.
    #[error("span is not on a character boundary")]
    NotCharBoundary {
        /// Character index whose byte offset is not a boundary.
        char_index: u32,
    },
    /// The request was cancelled; no partial snippet list is returned.
    #[error("cancelled")]
    Cancelled,
    /// A snippet configuration value is outside its documented range.
    #[error("invalid snippet config: {field}")]
    InvalidConfig {
        /// Field path, `snippets.*`.
        field: &'static str,
    },
    /// A scorer returned a wrong-length or non-finite score vector.
    #[error("scorer output invalid")]
    InvalidScorerOutput,
}

/// The closed set of snippet engines (SPEC-0011 §4.2).
///
/// `heuristic` is the default until the WP-4.10 bake-off report and an ADR cite
/// a better scorer (R24). A model value selects the manifest entry whose task
/// is `snippet`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnippetEngineKind {
    /// The model-free heuristic baseline (default).
    #[default]
    Heuristic,
    /// A bi-encoder challenger behind [`SnippetScorer`].
    BiEncoder,
    /// A cross-encoder challenger behind [`SnippetScorer`].
    CrossEncoder,
}

impl SnippetEngineKind {
    /// Every engine, in declaration order.
    pub const ALL: [Self; 3] = [Self::Heuristic, Self::BiEncoder, Self::CrossEncoder];

    /// Stable label for reports and canonical JSON.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Heuristic => "heuristic",
            Self::BiEncoder => "bi_encoder",
            Self::CrossEncoder => "cross_encoder",
        }
    }

    /// Whether the engine needs a provisioned model (R23).
    #[must_use]
    pub const fn needs_model(self) -> bool {
        !matches!(self, Self::Heuristic)
    }

    /// Manifest role a model engine resolves through (R24).
    ///
    /// The `heuristic` engine has no manifest entry; both model engines select
    /// the entry whose role task is [`ModelRole::Snippet`]. Resolution itself
    /// is the engine's, which owns the manifest (SPEC-0013).
    #[must_use]
    pub const fn manifest_role(self) -> Option<ModelRole> {
        match self {
            Self::Heuristic => None,
            Self::BiEncoder | Self::CrossEncoder => Some(ModelRole::Snippet),
        }
    }

    /// Strategy a snippet produced by this engine records.
    #[must_use]
    pub const fn strategy(self) -> SnippetStrategy {
        match self {
            Self::Heuristic => SnippetStrategy::Heuristic,
            Self::BiEncoder => SnippetStrategy::BiEncoder,
            Self::CrossEncoder => SnippetStrategy::CrossEncoder,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const _: fn() = || {
        // SPEC-0011-R22: the trait is usable from a shared pass (Send + Sync).
        fn assert_send_sync<T: Send + Sync + ?Sized>() {}
        assert_send_sync::<dyn SnippetScorer>();
    };

    #[test]
    fn snippet_scorer_is_send_sync() {
        // SPEC-0011-R22: compile assertion above; this test names the check.
        fn assert_send_sync<T: Send + Sync + ?Sized>() {}
        assert_send_sync::<dyn SnippetScorer>();
        assert_send_sync::<SnippetScorerId>();
    }

    #[test]
    fn scorer_selection_enum_is_closed_and_defaults_to_heuristic() {
        // SPEC-0011-R24: three engines, heuristic default, one strategy each.
        let mut covered = std::collections::BTreeSet::new();
        for engine in SnippetEngineKind::ALL {
            assert!(covered.insert(engine.label()));
            assert_eq!(engine.needs_model(), engine != SnippetEngineKind::Heuristic);
        }
        assert_eq!(covered.len(), 3);
        assert_eq!(SnippetEngineKind::default(), SnippetEngineKind::Heuristic);
        assert_eq!(
            SnippetEngineKind::Heuristic.strategy(),
            SnippetStrategy::Heuristic
        );
        // Nothing but a model engine resolves a manifest role.
        assert_eq!(SnippetEngineKind::Heuristic.manifest_role(), None);
    }

    #[test]
    fn model_scorer_is_resolved_by_manifest_task() {
        // SPEC-0011-R24: a model engine selects the manifest entry whose task is
        // `snippet`; the heuristic engine never looks one up.
        for engine in [
            SnippetEngineKind::BiEncoder,
            SnippetEngineKind::CrossEncoder,
        ] {
            let role = engine.manifest_role().expect("a model engine has a role");
            assert_eq!(role.task(), "snippet");
            assert_eq!(role, ModelRole::Snippet);
        }
    }

    #[test]
    fn snippet_error_renders_only_offsets_and_counts() {
        // SPEC-0011-R20: no variant can carry document or query text.
        let errors = [
            SnippetError::MissingOffsets,
            SnippetError::OffsetsOutOfRange {
                start: 3,
                end: 9,
                chars: 7,
            },
            SnippetError::NotCharBoundary { char_index: 4 },
            SnippetError::Cancelled,
            SnippetError::InvalidConfig {
                field: "snippets.window_min_chars",
            },
            SnippetError::InvalidScorerOutput,
        ];
        let sentinel = "sentinel-дир-42";
        for error in errors {
            let rendered = format!("{error} {error:?}");
            assert!(!rendered.contains(sentinel));
            assert!(!rendered.contains("document"));
        }
    }
}
