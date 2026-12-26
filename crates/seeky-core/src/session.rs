//! Progressive-search session payloads (SPEC-0002 §10.4.1, v2).
//!
//! These are the wire types of the pull transport: an opaque session id, the
//! per-session options, one emission as the caller receives it, and the
//! structured snippet projection of SPEC-0011. The session handle, the poll
//! result, and the terminal outcome live in `seeky-engine` because they
//! reference `seeky-search`'s `RankingError`.
//!
//! Privacy (SPEC-0002-R36): nothing here carries the query, a query digest,
//! document or passage text, a title, file name, path, or user identity. The
//! words to mark, the typed filters, and the words of the query hold pieces of
//! the query; they go to the caller only and are never logged. A hit
//! is the unchanged v1 `SearchHit`, and `HitSnippet` only projects offsets and
//! flags into that hit's snippet.

use crate::{
    DepthReport, Emission, FilterReport, Highlight, Locator, ProvisionCapabilities, RankingEvent,
    SearchOptions, SearchResponse, SearchTelemetry, SnippetStrategy, TypedFilter,
};
use serde::Serialize;
use std::fmt;

/// Process-local, opaque, monotonic session identifier.
///
/// Never derived from content or user data (SPEC-0002-R26). The `u64` is a
/// counter, not a hash: two sessions that search the same text get different
/// ids.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(transparent)]
pub struct SessionId(pub u64);

/// Per-session options; `search` is the v1.1 request options, unchanged.
#[derive(Clone, Debug, Default)]
pub struct SearchSessionOptions {
    /// Mode, filters, and telemetry flag of the v1.1 request options.
    pub search: SearchOptions,
    /// What a new session does to the previous interactive one.
    pub supersession: Supersession,
    /// Only lowers the configured stage budget; never raises it
    /// (SPEC-0002-R28).
    pub stop_after: Option<Emission>,
}

/// Supersession behavior of one session (SPEC-0002-R33).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Supersession {
    /// Sessions are independent (benchmarks and tests).
    #[default]
    None,
    /// The desktop's new-query behavior: the previous interactive session is
    /// superseded after validation succeeds.
    CancelActiveInteractive,
}

/// Why the search by meaning did not cover what a person expects
/// (SPEC-0002-R78). The first that holds, in this order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingMeaning {
    /// The semantic capability, the vector of the query, or the vectors failed.
    Failed,
    /// No model can make the vector of the query yet.
    NotReady,
    /// Not every passage has a vector yet.
    Partial,
}

/// One word of the query, as the rows name it (SPEC-0002-R79).
#[derive(Clone, Eq, PartialEq, Serialize)]
pub struct QueryWord {
    /// The word as typed. Text of the query: never logged.
    pub word: String,
    /// Whether its search covered the whole text of the files. Without that a
    /// file is not known to lack it.
    pub whole_text: bool,
}

/// The text of the query stays out of logs (SPEC-0017).
impl fmt::Debug for QueryWord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("QueryWord")
            .field("word_len", &self.word.len())
            .field("whole_text", &self.whole_text)
            .finish()
    }
}

/// Where the file of one result has one word.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct HitWord {
    /// The place of the word in `SearchUpdate.words`.
    pub word: usize,
    pub in_name: bool,
    pub in_folder: bool,
    /// In any passage of the file; for a word without `whole_text`, in the
    /// passage of the hit.
    pub in_text: bool,
}

/// Why one result is there: the words that its file has.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct HitWhy {
    /// Index into `SearchUpdate.response.hits`.
    pub hit_index: usize,
    pub words: Vec<HitWord>,
}

/// The words of a query and why each result of one list is there.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Reasons {
    pub words: Vec<QueryWord>,
    /// One for each result, in the order of the list.
    pub why: Vec<HitWhy>,
    /// No file that the search may return has any of the words.
    pub no_word: bool,
}

/// One emission: the complete ordered list, its diagnostics, and its flags.
#[derive(Clone, Debug, Serialize)]
pub struct SearchUpdate {
    /// Session that produced the update.
    pub session_id: SessionId,
    /// Emission point: `instant`, `hybrid`, `refined`, or `reranked`.
    pub stage: Emission,
    /// Zero-based, strictly increasing emission counter.
    pub sequence: u32,
    /// True exactly on the last update the session will deliver.
    pub is_final: bool,
    /// The unchanged v1 response: the full, ordered list of this emission.
    pub response: SearchResponse,
    /// One entry per hit that carries a snippet, in every update (R80).
    pub snippets: Vec<HitSnippet>,
    /// The words to mark in the texts of these results, the same for the
    /// snippet and every preview (SPEC-0002-R76).
    pub marks: Vec<crate::Mark>,
    /// The pieces of the query that were read as filters, in the order of the
    /// query; empty without one (SPEC-0002-R77).
    pub typed_filters: Vec<TypedFilter>,
    /// Set in the final update when the search by meaning did not cover what
    /// a person expects (SPEC-0002-R78).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meaning: Option<MissingMeaning>,
    /// The words of the query (SPEC-0002-R79). Absent, like `why`, when the
    /// list is not ordered by the score of SPEC-0010-R85.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<QueryWord>>,
    /// One entry for each hit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<Vec<HitWhy>>,
    /// Only in the final update.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_word: Option<bool>,
    /// The stages of this emission plus any degraded signal.
    pub events: Vec<RankingEvent>,
    /// Depth diagnostics of this emission.
    pub depth: DepthReport,
    /// Filter diagnostics when the session requested a filter.
    pub filter: Option<FilterReport>,
    /// Opt-in stage timings of this emission.
    pub telemetry: Option<SearchTelemetry>,
    /// The provisioner's capability set, unchanged (SPEC-0013-R31).
    pub capabilities: ProvisionCapabilities,
    /// Monotonic time from session start to this update, in nanoseconds.
    pub elapsed_ns: u64,
    /// `RankingConfig.version` the session used.
    pub config_version: u32,
    /// `RankingConfig::config_hash()` of the session's configuration.
    pub config_hash: String,
}

/// The structured snippet of one hit; the text is `response.hits[i].snippet`.
///
/// SPEC-0011-R31/-R32: byte ranges are into the hit's snippet string, and the
/// canonical document offsets are the snippet's own. No text is duplicated.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct HitSnippet {
    /// Index into `SearchUpdate.response.hits`.
    pub hit_index: usize,
    /// Inclusive byte offset into the canonical document text.
    pub start_utf8: u32,
    /// Exclusive byte offset into the canonical document text.
    pub end_utf8: u32,
    /// Non-overlapping highlight ranges into the hit's snippet string.
    pub highlights: Vec<Highlight>,
    /// Text was cut before `start_utf8`.
    pub leading_truncated: bool,
    /// Text was cut after `end_utf8`.
    pub trailing_truncated: bool,
    /// The passage's locator, unchanged.
    pub locator: Locator,
    /// Scorer that produced the snippet.
    pub strategy: SnippetStrategy,
}

impl HitSnippet {
    /// Build the projection from one SPEC-0011 snippet, at `hit_index`.
    #[must_use]
    pub fn project(hit_index: usize, snippet: &crate::Snippet) -> Self {
        Self {
            hit_index,
            start_utf8: snippet.start_utf8,
            end_utf8: snippet.end_utf8,
            highlights: snippet.highlights.clone(),
            leading_truncated: snippet.leading_truncated,
            trailing_truncated: snippet.trailing_truncated,
            locator: snippet.locator,
            strategy: snippet.strategy,
        }
    }
}

/// Engine-level query-embedding cache settings; not a ranking knob
/// (SPEC-0002 §10.5.6).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueryCacheConfig {
    /// Whether the cache looks up and inserts at all.
    pub enabled: bool,
    /// Maximum retained embeddings; `1..=4096` when enabled.
    pub capacity: usize,
}

impl Default for QueryCacheConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            capacity: 256,
        }
    }
}

impl QueryCacheConfig {
    /// Smallest accepted capacity when enabled.
    pub const MIN_CAPACITY: usize = 1;
    /// Largest accepted capacity.
    pub const MAX_CAPACITY: usize = 4096;

    /// Check the documented bounds; a disabled cache ignores the capacity.
    ///
    /// # Errors
    ///
    /// The field name and the accepted range, never a value, so a caller can
    /// report it without leaking configuration content.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.enabled && !(Self::MIN_CAPACITY..=Self::MAX_CAPACITY).contains(&self.capacity) {
            return Err("capacity must be in 1..=4096");
        }
        Ok(())
    }
}
