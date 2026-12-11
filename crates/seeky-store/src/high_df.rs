//! Corpus-adaptive high-document-frequency term cache (ADR-0070,
//! SPEC-0006-R44).
//!
//! The store keeps every token in FTS5 (ADR-0030), so a natural-language `OR`
//! query still pays for the full postings walk of its function words. This
//! module reads the compact FTS5 term dictionary through `fts5vocab(...,
//! 'row')` and caches the terms whose document frequency crosses a configurable
//! ratio. The search path only reads the cached `Arc`; it never runs SQL to
//! discover what to prune.
//!
//! Readers are `query_only` connections, and SQLite rejects the `temp` schema
//! write that `fts5vocab` needs there (`attempt to write a readonly database`).
//! The writer connection therefore refreshes the set and publishes an immutable
//! snapshot on [`HighDfCache`]; a reader only clones the pointer.

use crate::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// `store_meta` key prefix of a persisted high-DF memo (ADR-0095).
///
/// The row is derived data: it is validated against the instance's current
/// unit count before use and a missing or invalid row only costs one
/// asynchronous rebuild.
const MEMO_PREFIX: &str = "high_df_v1:";

/// Below this many passages pruning is disabled: a tiny or smoke corpus has no
/// stable notion of a "high-DF" term, and `S1` is already far inside budget.
pub(crate) const MIN_PASSAGES_FOR_PRUNING: u64 = 1_000;

/// Default share of the corpus at or above which a term is low-information.
pub(crate) const HIGH_DF_RATIO: f64 = 0.50;

/// One immutable high-DF set of one lexical instance.
#[derive(Debug)]
pub(crate) struct HighDfTerms {
    /// Instance unit count the set was computed from.
    pub(crate) units_at_build: u64,
    /// Folded terms at or above the threshold.
    pub(crate) terms: HashSet<String>,
}

/// On-disk shape of one high-DF memo (ADR-0095).
#[derive(Debug, Deserialize, Serialize)]
struct HighDfMemo {
    units_at_build: u64,
    /// Sorted so the row is deterministic and cheap to compare in tests.
    terms: Vec<String>,
}

fn memo_key(instance_id: i64) -> String {
    format!("{MEMO_PREFIX}{instance_id}")
}

/// The ADR-0070 refresh band: a set is reusable while the corpus moved by
/// less than 20% (a large shrink also rebuilds).
fn within_growth_band(units: u64, units_at_build: u64) -> bool {
    let built = units_at_build.max(1);
    units.abs_diff(units_at_build).saturating_mul(5) < built
}

/// Read one memo; an absent, corrupt, or out-of-band row is simply absent.
fn read_memo(connection: &Connection, instance_id: i64) -> Option<HighDfTerms> {
    let text: Option<String> = connection
        .prepare_cached("SELECT value FROM store_meta WHERE key = ?1")
        .ok()?
        .query_row(params![memo_key(instance_id)], |row| row.get(0))
        .optional()
        .ok()?;
    let memo: HighDfMemo = serde_json::from_str(&text?).ok()?;
    Some(HighDfTerms {
        units_at_build: memo.units_at_build,
        terms: memo.terms.into_iter().collect(),
    })
}

/// Write one memo. The row is derived data: a serialization or write failure
/// is reported to the caller, which logs and keeps the in-memory set.
fn write_memo(connection: &Connection, instance_id: i64, terms: &HighDfTerms) -> Result<()> {
    let mut sorted: Vec<String> = terms.terms.iter().cloned().collect();
    sorted.sort_unstable();
    let Ok(text) = serde_json::to_string(&HighDfMemo {
        units_at_build: terms.units_at_build,
        terms: sorted,
    }) else {
        return Ok(());
    };
    connection
        .prepare_cached(
            "INSERT INTO store_meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .map_err(crate::error::sqlite_to_store_error)?
        .execute(params![memo_key(instance_id), text])
        .map_err(crate::error::sqlite_to_store_error)?;
    Ok(())
}

/// The in-memory high-DF sets, one per in-SQLite lexical instance.
#[derive(Clone, Debug)]
pub(crate) struct HighDfCache {
    entries: Arc<RwLock<HashMap<i64, Arc<HighDfTerms>>>>,
    df_ratio: f64,
    min_passages: u64,
    /// Counts actual `fts5vocab` walks (test seam, `None` in production).
    scans: Option<Arc<AtomicU64>>,
}

impl HighDfCache {
    /// A cache with the configured ratio and minimum corpus size.
    ///
    /// A ratio of `1.0` or above (or a non-finite/non-positive ratio) disables
    /// pruning: the source has no high-DF terms.
    pub(crate) fn new(df_ratio: f64, min_passages: u64) -> Self {
        Self {
            entries: Arc::new(RwLock::new(HashMap::new())),
            df_ratio,
            min_passages,
            scans: None,
        }
    }

    /// Count real `fts5vocab` walks through `scans` (test seam).
    pub(crate) fn with_scan_counter(mut self, scans: Option<Arc<AtomicU64>>) -> Self {
        self.scans = scans;
        self
    }

    /// Whether the configured ratio admits pruning at all.
    pub(crate) fn is_enabled(&self) -> bool {
        self.df_ratio.is_finite() && self.df_ratio > 0.0 && self.df_ratio < 1.0
    }

    /// The cached set of one instance, when it has one.
    pub(crate) fn terms_for(&self, instance_id: i64) -> Option<Arc<HighDfTerms>> {
        self.entries
            .read()
            .ok()
            .and_then(|entries| entries.get(&instance_id).cloned())
    }

    /// Publish the persisted memos of the active lexical instances (ADR-0095).
    ///
    /// A memo is used only while its instance still serves text and the corpus
    /// moved by less than the ADR-0070 20% band. Anything else is left for the
    /// asynchronous warm; a missing, corrupt, or stale row never fails the
    /// open. Returns the number of memos published.
    pub(crate) fn load_persisted(&self, connection: &Connection) -> Result<usize> {
        if !self.is_enabled() {
            return Ok(0);
        }
        let mut loaded = 0;
        for (instance_id, units) in active_lexical_instances(connection)? {
            if units < self.min_passages {
                continue;
            }
            let Some(memo) = read_memo(connection, instance_id) else {
                continue;
            };
            if !within_growth_band(units, memo.units_at_build) {
                continue;
            }
            if let Ok(mut entries) = self.entries.write() {
                entries.insert(instance_id, Arc::new(memo));
                loaded += 1;
            }
        }
        Ok(loaded)
    }

    /// Refresh one instance when it is missing or its unit count moved by at
    /// least 20% (including a large shrink).
    ///
    /// Returns whether the set was rebuilt. Runs only on the writer connection;
    /// a reader's `query_only` connection never reaches here.
    pub(crate) fn maybe_refresh(
        &self,
        connection: &Connection,
        instance_id: i64,
        units: u64,
    ) -> Result<bool> {
        self.maybe_refresh_inner(connection, instance_id, units, false)
    }

    /// Rebuild one instance's set even when its unit count did not move.
    ///
    /// Used by `RebuildLexical`: the FTS table was rewritten without changing
    /// `index_instances.units`, so the growth threshold would otherwise keep a
    /// stale set.
    #[cfg(test)]
    pub(crate) fn maybe_refresh_forced(
        &self,
        connection: &Connection,
        instance_id: i64,
        units: u64,
    ) -> Result<bool> {
        self.maybe_refresh_inner(connection, instance_id, units, true)
    }

    fn maybe_refresh_inner(
        &self,
        connection: &Connection,
        instance_id: i64,
        units: u64,
        force: bool,
    ) -> Result<bool> {
        if !self.is_enabled() || units < self.min_passages {
            if let Ok(mut entries) = self.entries.write() {
                entries.remove(&instance_id);
            }
            return Ok(false);
        }
        if !force && let Some(current) = self.terms_for(instance_id) {
            let built = current.units_at_build.max(1);
            let difference = units.abs_diff(current.units_at_build);
            if difference.saturating_mul(5) < built {
                return Ok(false);
            }
        }
        let threshold = threshold_for(units, self.df_ratio);
        if let Some(scans) = &self.scans {
            scans.fetch_add(1, Ordering::Relaxed);
        }
        let terms = high_df_terms(connection, instance_id, threshold)?;
        let count = terms.len();
        let built = HighDfTerms {
            units_at_build: units,
            terms,
        };
        // The memo is derived data: a write failure keeps the in-memory set
        // and only costs the next process one rebuild.
        if let Err(error) = write_memo(connection, instance_id, &built) {
            tracing::debug!(
                target: "seeky::store",
                instance_id,
                error = %error,
                "high-DF memo could not be persisted"
            );
        }
        if let Ok(mut entries) = self.entries.write() {
            entries.insert(instance_id, Arc::new(built));
        }
        tracing::debug!(
            target: "seeky::store",
            instance_id,
            units,
            terms = count,
            "high-DF term cache refreshed"
        );
        Ok(true)
    }

    /// Refresh every active text generation's lexical instance (open and
    /// promotion).
    pub(crate) fn refresh_active(&self, connection: &Connection) -> Result<()> {
        self.refresh_active_inner(connection, false)
    }

    /// Refresh every active lexical instance regardless of the growth band
    /// (a forced lexical rebuild).
    pub(crate) fn refresh_active_forced(&self, connection: &Connection) -> Result<()> {
        self.refresh_active_inner(connection, true)
    }

    fn refresh_active_inner(&self, connection: &Connection, force: bool) -> Result<()> {
        if !self.is_enabled() {
            return Ok(());
        }
        for (instance_id, units) in active_lexical_instances(connection)? {
            self.maybe_refresh_inner(connection, instance_id, units, force)?;
        }
        Ok(())
    }

    /// Refresh the lexical instances a commit touched.
    pub(crate) fn refresh_touched(
        &self,
        connection: &Connection,
        touched: &BTreeSet<i64>,
    ) -> Result<()> {
        if !self.is_enabled() || touched.is_empty() {
            return Ok(());
        }
        let placeholders = touched.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT id, units FROM index_instances
             WHERE kind = 'lexical' AND location = 'sqlite'
               AND backend != 'fts5-trigram' AND id IN ({placeholders})"
        );
        let mut statement = connection
            .prepare_cached(&sql)
            .map_err(crate::error::sqlite_to_store_error)?;
        let values: Vec<&dyn rusqlite::ToSql> = touched
            .iter()
            .map(|id| id as &dyn rusqlite::ToSql)
            .collect();
        let rows = statement
            .query_map(values.as_slice(), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(crate::error::sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(crate::error::sqlite_to_store_error)?;
        for (instance_id, units) in rows {
            let units = u64::try_from(units).unwrap_or(0);
            self.maybe_refresh(connection, instance_id, units)?;
        }
        Ok(())
    }

    /// Drop cached sets whose instance is no longer a live non-trigram lexical
    /// instance (collection, retirement, or a trigram set written by an older
    /// build).
    pub(crate) fn retain_live(&self, connection: &Connection) -> Result<()> {
        let mut statement = connection
            .prepare_cached(
                "SELECT DISTINCT gc.instance_id
                 FROM generation_components gc
                 JOIN generations g ON g.id = gc.generation_id
                 JOIN index_instances i ON i.id = gc.instance_id
                 WHERE g.state IN ('active', 'building')
                   AND i.kind = 'lexical' AND i.location = 'sqlite'
                   AND i.backend != 'fts5-trigram'",
            )
            .map_err(crate::error::sqlite_to_store_error)?;
        let live: HashSet<i64> = statement
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(crate::error::sqlite_to_store_error)?
            .collect::<rusqlite::Result<HashSet<_>>>()
            .map_err(crate::error::sqlite_to_store_error)?;
        if let Ok(mut entries) = self.entries.write() {
            entries.retain(|instance_id, _| live.contains(instance_id));
        }
        // A retired instance's memo is unreachable, but it would survive a
        // generation that reused its id in a different store shape; delete it
        // with the collection (ADR-0095). The memo is derived data, so a
        // partial test schema (or a transient write failure) must not fail the
        // collection that already evicted the in-memory entry.
        prune_stale_memos(connection, &live);
        Ok(())
    }

    /// Whether one instance already has a cached set (tests and diagnostics).
    #[doc(hidden)]
    #[must_use]
    pub(crate) fn cached_units(&self, instance_id: i64) -> Option<u64> {
        self.terms_for(instance_id)
            .map(|terms| terms.units_at_build)
    }
}

/// Best-effort cleanup of memos whose instance is no longer live.
fn prune_stale_memos(connection: &Connection, live: &HashSet<i64>) {
    if let Err(error) = prune_stale_memos_inner(connection, live) {
        tracing::debug!(
            target: "seeky::store",
            error = %error,
            "high-DF memo cleanup failed"
        );
    }
}

fn prune_stale_memos_inner(connection: &Connection, live: &HashSet<i64>) -> Result<()> {
    let stale: Vec<String> = {
        // GLOB keeps the underscore literal; LIKE would treat it as a
        // wildcard and could match an unrelated key.
        let mut statement = connection
            .prepare("SELECT key FROM store_meta WHERE key GLOB 'high_df_v1:*'")
            .map_err(crate::error::sqlite_to_store_error)?;
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(crate::error::sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(crate::error::sqlite_to_store_error)?
    };
    for key in stale {
        let instance_id = key
            .strip_prefix(MEMO_PREFIX)
            .and_then(|value| value.parse::<i64>().ok());
        if instance_id.is_none_or(|id| !live.contains(&id)) {
            connection
                .prepare_cached("DELETE FROM store_meta WHERE key = ?1")
                .map_err(crate::error::sqlite_to_store_error)?
                .execute(params![key])
                .map_err(crate::error::sqlite_to_store_error)?;
        }
    }
    Ok(())
}

/// The active text lexical instances and their unit counts.
fn active_lexical_instances(connection: &Connection) -> Result<Vec<(i64, u64)>> {
    let mut statement = connection
        .prepare_cached(
            "SELECT i.id, i.units
             FROM index_instances i
             JOIN generation_components gc ON gc.instance_id = i.id
             JOIN generations g ON g.id = gc.generation_id
             WHERE g.state = 'active' AND g.channel_id = 'text'
               AND i.kind = 'lexical' AND i.location = 'sqlite'
               AND i.backend != 'fts5-trigram'",
        )
        .map_err(crate::error::sqlite_to_store_error)?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .map_err(crate::error::sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(crate::error::sqlite_to_store_error)?;
    Ok(rows
        .into_iter()
        .map(|(id, units)| (id, u64::try_from(units).unwrap_or(0)))
        .collect())
}

/// The absolute document-frequency threshold for one corpus size.
fn threshold_for(units: u64, ratio: f64) -> i64 {
    let value = (units as f64 * ratio).ceil();
    if value >= i64::MAX as f64 {
        i64::MAX
    } else if value <= 0.0 {
        1
    } else {
        value as i64
    }
}

/// Read the terms at or above `threshold` through `fts5vocab` row mode.
///
/// `fts5vocab(main, <table>, 'row')` is created in the `temp` schema so the
/// main database is never modified. The syntax is the only cross-schema form
/// SQLite accepts for a `temp` vocabulary table; it is verified by the unit
/// test below.
fn high_df_terms(
    connection: &Connection,
    instance_id: i64,
    threshold: i64,
) -> Result<HashSet<String>> {
    let table = crate::db::lexical_table_name(instance_id);
    let vocab = format!("temp.seeky_high_df_{instance_id}");
    connection
        .execute_batch(&format!(
            "DROP TABLE IF EXISTS {vocab};
             CREATE VIRTUAL TABLE {vocab} USING fts5vocab(main, {table}, 'row');"
        ))
        .map_err(crate::error::sqlite_to_store_error)?;
    let result = (|| -> Result<HashSet<String>> {
        let mut statement = connection
            .prepare(&format!("SELECT term FROM {vocab} WHERE doc >= ?1"))
            .map_err(crate::error::sqlite_to_store_error)?;
        let rows = statement
            .query_map(params![threshold], |row| row.get::<_, String>(0))
            .map_err(crate::error::sqlite_to_store_error)?;
        let mut terms = HashSet::new();
        for term in rows {
            terms.insert(term.map_err(crate::error::sqlite_to_store_error)?);
        }
        Ok(terms)
    })();
    let _ = connection.execute_batch(&format!("DROP TABLE IF EXISTS {vocab};"));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocabulary_database() -> Connection {
        let connection = Connection::open_in_memory().expect("in-memory sqlite");
        connection
            .execute_batch(
                "CREATE VIRTUAL TABLE lexical_fts_1 USING fts5(
                   text, content='', contentless_delete=1,
                   tokenize='unicode61 remove_diacritics 2'
                 );",
            )
            .expect("fts5 table");
        for (rowid, text) in [
            (1_i64, "o gato de café"),
            (2, "o cão de rua"),
            (3, "gato e cão"),
            (4, "relatório de gato"),
        ] {
            connection
                .execute(
                    "INSERT INTO lexical_fts_1(rowid, text) VALUES (?1, ?2)",
                    params![rowid, text],
                )
                .expect("fts5 row");
        }
        connection
    }

    // SPEC-0006-R44 / SPEC-0010-R63: fts5vocab reports the exact per-term
    // document frequencies without walking the postings lists.
    #[test]
    fn fts5vocab_reports_exact_term_document_frequencies() {
        let connection = vocabulary_database();
        // `fts5vocab` in row mode reports the exact document frequency of each
        // stored (already folded) term. Cross-check every row against an FTS5
        // `MATCH` count before testing the threshold filter.
        connection
            .execute_batch(
                "CREATE VIRTUAL TABLE temp.vocab_check
                 USING fts5vocab(main, lexical_fts_1, 'row');",
            )
            .expect("vocab check table");
        let rows: Vec<(String, i64)> = connection
            .prepare("SELECT term, doc FROM temp.vocab_check")
            .expect("prepare vocab")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query vocab")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("collect vocab");
        assert!(!rows.is_empty());
        for (term, doc) in &rows {
            let expression = format!("\"{}\"", term.replace('"', "\"\""));
            let matches: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM lexical_fts_1 WHERE lexical_fts_1 MATCH ?1",
                    params![expression],
                    |row| row.get(0),
                )
                .expect("match count");
            assert_eq!(*doc, matches, "{term}");
        }
        connection
            .execute_batch("DROP TABLE temp.vocab_check;")
            .expect("drop vocab check");

        let terms = high_df_terms(&connection, 1, 2).expect("high-df terms");
        assert_eq!(
            terms,
            HashSet::from([
                "cao".to_string(),
                "de".to_string(),
                "gato".to_string(),
                "o".to_string()
            ])
        );
        // "café" is folded to "cafe" by the analyzer, exactly as FTS5 stores
        // it.
        assert!(!terms.contains("cafe"));

        // Cross-check every vocabulary row against a COUNT over the same table:
        // the document frequency is the number of matching rows, not the
        // number of postings.
        for (term, expected) in [
            ("de", 3_i64),
            ("gato", 3),
            ("o", 2),
            ("cafe", 1),
            ("cao", 2),
        ] {
            let threshold = if expected >= 3 { 3 } else { expected };
            let filtered = high_df_terms(&connection, 1, threshold).expect("threshold probe");
            assert_eq!(
                filtered.contains(term),
                expected >= threshold,
                "{term} at threshold {threshold}"
            );
        }

        // A delete removes the row from the vocabulary, so the cache never
        // keeps a term high-DF after its documents are gone.
        connection
            .execute("DELETE FROM lexical_fts_1 WHERE rowid = 3", [])
            .expect("delete");
        let after = high_df_terms(&connection, 1, 2).expect("after delete");
        assert!(after.contains("gato"));
        assert!(!after.contains("cao"));
    }

    // SPEC-0006-R44: the writer-side refresh exists because a `query_only`
    // reader cannot create the `temp` virtual table `fts5vocab` needs.
    #[test]
    fn query_only_reader_cannot_create_a_temp_vocab_table() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("probe.db");
        {
            let writer = Connection::open(&path).expect("write connection");
            writer
                .execute_batch(
                    "CREATE VIRTUAL TABLE lexical_fts_1 USING fts5(
                       text, content='', contentless_delete=1,
                       tokenize='unicode61 remove_diacritics 2'
                     );
                     INSERT INTO lexical_fts_1(rowid, text) VALUES (1, 'o gato');",
                )
                .expect("probe data");
        }
        let reader = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("read-only reader");
        reader
            .execute_batch("PRAGMA query_only=ON;")
            .expect("query_only");
        let error = reader
            .execute_batch(
                "CREATE VIRTUAL TABLE temp.seeky_probe
                 USING fts5vocab(main, lexical_fts_1, 'row');",
            )
            .expect_err("query_only must reject the temp schema write");
        assert!(
            error.to_string().contains("readonly"),
            "unexpected error: {error}"
        );
    }

    fn cache_database() -> Connection {
        let connection = vocabulary_database();
        connection
            .execute_batch(
                "CREATE TABLE generations(
                   id INTEGER PRIMARY KEY, channel_id TEXT, state TEXT
                 );
                 CREATE TABLE index_instances(
                   id INTEGER PRIMARY KEY, kind TEXT, backend TEXT,
                   location TEXT, units INTEGER
                 );
                 CREATE TABLE generation_components(
                   generation_id INTEGER, instance_id INTEGER
                 );
                 CREATE VIRTUAL TABLE lexical_fts_3 USING fts5(
                   text, content='', contentless_delete=1,
                   tokenize='unicode61 remove_diacritics 2'
                 );
                 INSERT INTO lexical_fts_3(rowid, text) VALUES (1, 'gato de rua');
                 INSERT INTO generations VALUES (1, 'text', 'active');
                 INSERT INTO generations VALUES (2, 'text', 'retired');
                 INSERT INTO index_instances VALUES
                   (1, 'lexical', 'fts5-unicode61', 'sqlite', 10);
                 INSERT INTO index_instances VALUES
                   (2, 'lexical', 'fts5-trigram', 'sqlite', 10);
                 INSERT INTO index_instances VALUES
                   (3, 'lexical', 'fts5-unicode61', 'sqlite', 10);
                 INSERT INTO generation_components VALUES (1, 1);
                 INSERT INTO generation_components VALUES (1, 2);
                 INSERT INTO generation_components VALUES (2, 3);",
            )
            .expect("metadata schema");
        connection
    }

    // SPEC-0006-R44: only live non-trigram lexical instances get a set, and
    // collection/retirement evicts the entries instead of keeping them forever.
    #[test]
    fn trigram_and_retired_instances_are_not_cached() {
        let connection = cache_database();
        let cache = HighDfCache::new(HIGH_DF_RATIO, 1);
        cache.refresh_active(&connection).expect("refresh active");
        assert!(cache.terms_for(1).is_some(), "active unicode61 is cached");
        assert!(
            cache.terms_for(2).is_none(),
            "the trigram instance is never cached"
        );

        // A retired instance can be cached only if some caller asks directly;
        // collection then evicts it.
        cache.maybe_refresh(&connection, 3, 10).expect("retired");
        assert!(cache.terms_for(3).is_some());
        cache.retain_live(&connection).expect("retain live");
        assert!(cache.terms_for(1).is_some());
        assert!(cache.terms_for(3).is_none());
    }

    // SPEC-0006-R44: a lexical rebuild rewrites the FTS table without changing
    // `units`, so the forced refresh must not take the growth early-exit.
    #[test]
    fn forced_refresh_rebuilds_at_the_same_unit_count() {
        let connection = vocabulary_database();
        let cache = HighDfCache::new(HIGH_DF_RATIO, 1);
        assert!(cache.maybe_refresh(&connection, 1, 4).expect("initial"));
        assert!(!cache.terms_for(1).expect("cached").terms.is_empty());
        connection
            .execute("DELETE FROM lexical_fts_1", [])
            .expect("empty the table");
        assert!(
            !cache.maybe_refresh(&connection, 1, 4).expect("growth band"),
            "the same unit count stays inside the growth band"
        );
        assert!(
            !cache.terms_for(1).expect("still cached").terms.is_empty(),
            "the unforced call keeps the stale set"
        );
        assert!(
            cache
                .maybe_refresh_forced(&connection, 1, 4)
                .expect("forced"),
            "the forced call rebuilds"
        );
        assert!(cache.terms_for(1).expect("cached").terms.is_empty());
    }

    #[test]
    fn below_the_minimum_corpus_never_builds() {
        let connection = vocabulary_database();
        let cache = HighDfCache::new(HIGH_DF_RATIO, 1_000);
        assert!(!cache.maybe_refresh(&connection, 1, 4).expect("refresh"));
        assert!(cache.terms_for(1).is_none());
    }

    #[test]
    fn refresh_happens_at_twenty_percent_growth() {
        let connection = vocabulary_database();
        let cache = HighDfCache::new(HIGH_DF_RATIO, 1);
        assert!(cache.maybe_refresh(&connection, 1, 100).expect("initial"));
        assert!(
            !cache
                .maybe_refresh(&connection, 1, 119)
                .expect("small growth")
        );
        assert!(
            cache
                .maybe_refresh(&connection, 1, 120)
                .expect("20 percent")
        );
        assert_eq!(cache.cached_units(1), Some(120));
    }

    #[test]
    fn threshold_is_ceiling_of_ratio() {
        assert_eq!(threshold_for(1_000, 0.5), 500);
        assert_eq!(threshold_for(1_001, 0.5), 501);
        assert_eq!(threshold_for(3, 0.3), 1);
        assert_eq!(threshold_for(0, 0.5), 1);
    }
}
