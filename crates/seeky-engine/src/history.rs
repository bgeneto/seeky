//! Engine search-history methods (SPEC-0002 §11.4.2).
//!
//! Recording is not part of search. These methods take the store writer only
//! for their own transaction and never a read snapshot or the inference lock.

use crate::Result;
use crate::engine::{Engine, EngineError};
use seeky_core::MetadataFilter;
use seeky_store::{
    RecordedHistory, canonical_history_filter, clear_history, decode_history_filter,
    delete_history, empty_history_filter_json, history_enabled, history_now_ms, list_history,
    record_history, set_history_enabled,
};
use std::fmt;
use std::path::PathBuf;
use std::time::Instant;

/// `AUTOINCREMENT` history id. Never zero, never reused.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SearchHistoryId(i64);

impl SearchHistoryId {
    /// Decimal form used on the command boundary (SPEC-0002-R60).
    #[must_use]
    pub fn to_decimal(self) -> String {
        self.0.to_string()
    }

    /// Parse a canonical decimal string of a positive `i64`.
    ///
    /// `None` when the text is empty, signed, fractional, padded, or out of range.
    #[must_use]
    pub fn from_decimal(text: &str) -> Option<Self> {
        if text.is_empty()
            || text.starts_with('+')
            || text.starts_with('-')
            || !text.bytes().all(|byte| byte.is_ascii_digit())
            || (text.len() > 1 && text.starts_with('0'))
        {
            return None;
        }
        let value: i64 = text.parse().ok()?;
        (value > 0).then_some(Self(value))
    }

    #[must_use]
    pub(crate) fn from_raw(id: i64) -> Option<Self> {
        (id > 0).then_some(Self(id))
    }
}

impl fmt::Display for SearchHistoryId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// One recorded search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchHistoryEntry {
    /// Row id.
    pub id: SearchHistoryId,
    /// Query text, byte for byte.
    pub query: String,
    /// Active filters. Default when the stored filter had no predicate.
    pub filters: MetadataFilter,
    /// UTC Unix milliseconds.
    pub recorded_at_ms: i64,
}

impl Engine {
    /// Record one committed search.
    ///
    /// `Ok(None)` when the query is empty or whitespace, when history is off,
    /// or when `search.history.enabled` is any value other than absent or `1`.
    /// That call writes nothing. An invalid filter is `InvalidInput` naming
    /// only the field, and only when a row would otherwise be recorded.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a malformed filter, `Storage` for a failed transaction.
    pub fn record_search(
        &self,
        query: &str,
        filters: Option<&MetadataFilter>,
    ) -> Result<Option<SearchHistoryId>> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "history.record",
            inserted = false,
            deleted = 0u64,
            remaining = 0u64,
            enabled = false,
            duration_ns = 0u64,
            id = tracing::field::Empty,
        );
        let _entered = span.enter();
        if query.trim().is_empty() {
            span.record(
                "duration_ns",
                u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
            );
            return Ok(None);
        }
        let path = database_path(self)?;
        let enabled = history_enabled(&path)?;
        span.record("enabled", enabled);
        if !enabled {
            span.record(
                "duration_ns",
                u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
            );
            return Ok(None);
        }
        let json = match filters {
            None => empty_history_filter_json().to_string(),
            Some(filter) => canonical_history_filter(filter)
                .map_err(|field| EngineError::InvalidInput(field.to_string()))?,
        };
        let RecordedHistory {
            id: inserted,
            deleted,
            remaining,
        } = record_history(&path, query, &json, history_now_ms())?;
        span.record("inserted", inserted.is_some());
        span.record("deleted", deleted);
        span.record("remaining", remaining);
        if let Some(id) = inserted {
            span.record("id", id);
        }
        span.record(
            "duration_ns",
            u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
        );
        Ok(inserted.and_then(SearchHistoryId::from_raw))
    }

    /// Every well-formed entry, newest first.
    ///
    /// # Errors
    ///
    /// A typed store read failure.
    pub fn list_search_history(&self) -> Result<Vec<SearchHistoryEntry>> {
        let started = Instant::now();
        let span = tracing::info_span!("history.list", remaining = 0u64, duration_ns = 0u64,);
        let _entered = span.enter();
        let path = database_path(self)?;
        let rows = list_history(&path)?;
        let mut entries = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(filters) = decode_history_filter(&row.filters_json) else {
                continue;
            };
            let Some(id) = SearchHistoryId::from_raw(row.id) else {
                continue;
            };
            entries.push(SearchHistoryEntry {
                id,
                query: row.query,
                filters,
                recorded_at_ms: row.recorded_at_ms,
            });
        }
        span.record(
            "remaining",
            u64::try_from(entries.len()).unwrap_or(u64::MAX),
        );
        span.record(
            "duration_ns",
            u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
        );
        Ok(entries)
    }

    /// Delete one entry. An unknown id deletes nothing else.
    ///
    /// # Errors
    ///
    /// A typed store failure. `NotFound` is not used.
    pub fn delete_search_history(&self, id: SearchHistoryId) -> Result<()> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "history.delete",
            deleted = 0u64,
            id = id.0,
            duration_ns = 0u64,
        );
        let _entered = span.enter();
        let path = database_path(self)?;
        let deleted = delete_history(&path, id.0)?;
        span.record("deleted", deleted);
        span.record(
            "duration_ns",
            u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
        );
        Ok(())
    }

    /// Delete every entry. The enabled flag is unchanged.
    ///
    /// # Errors
    ///
    /// A typed store failure.
    pub fn clear_search_history(&self) -> Result<()> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "history.clear",
            deleted = 0u64,
            remaining = 0u64,
            duration_ns = 0u64,
        );
        let _entered = span.enter();
        let path = database_path(self)?;
        let deleted = clear_history(&path)?;
        span.record("deleted", deleted);
        span.record("remaining", 0u64);
        span.record(
            "duration_ns",
            u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
        );
        Ok(())
    }

    /// `true` only when `search.history.enabled` is absent or `1`.
    ///
    /// # Errors
    ///
    /// A typed store read failure.
    pub fn search_history_enabled(&self) -> Result<bool> {
        Ok(history_enabled(&database_path(self)?)?)
    }

    /// `false` stores `0` and deletes every row in one transaction.
    ///
    /// # Errors
    ///
    /// A typed store failure. The key and the rows are unchanged when it fails.
    pub fn set_search_history_enabled(&self, enabled: bool) -> Result<()> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "history.set_enabled",
            enabled,
            deleted = 0u64,
            duration_ns = 0u64,
        );
        let _entered = span.enter();
        let path = database_path(self)?;
        set_history_enabled(&path, enabled)?;
        span.record(
            "duration_ns",
            u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
        );
        Ok(())
    }
}

fn database_path(engine: &Engine) -> Result<PathBuf> {
    Ok(PathBuf::from(engine.status()?.db_path))
}
