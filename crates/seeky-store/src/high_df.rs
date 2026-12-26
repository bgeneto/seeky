//! The common terms of one lexical instance (ADR-0070, ADR-0104,
//! SPEC-0006-R44).
//!
//! The store keeps every token in FTS5 (ADR-0030), so a natural-language `OR`
//! query pays for the full postings walk of each word, and of each word that
//! starts with it. This module reads the compact FTS5 term dictionary through
//! `fts5vocab(..., 'row')` once and caches which terms a plain query drops and
//! which short prefixes it searches as whole words. The search path only reads
//! the cached `Arc`; it never runs SQL to decide.
//!
//! Readers are `query_only` connections, and SQLite rejects the `temp` schema
//! write that `fts5vocab` needs there (`attempt to write a readonly database`).
//! The writer connection therefore refreshes the set and publishes an immutable
//! snapshot on [`HighDfCache`]; a reader only clones the pointer.

use crate::Result;
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::Concept;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// `store_meta` key prefix of a persisted high-DF memo (ADR-0095).
///
/// The row is derived data: it is validated against the rules of this build and
/// the instance's current unit count before use, and a missing or invalid row
/// only costs one asynchronous rebuild.
const MEMO_PREFIX: &str = "high_df_v2:";

/// The memo of the versions before ADR-0104: other rules, so never read.
const OLD_MEMO_PREFIX: &str = "high_df_v1:";

/// Below this many passages pruning is disabled: a tiny or smoke corpus has no
/// stable notion of a "high-DF" term, and `S1` is already far inside budget.
pub(crate) const MIN_PASSAGES_FOR_PRUNING: u64 = 1_000;

/// Passages that the full text reads of a search for common words only: those
/// stored last among the ones that have one of the words (SPEC-0010-R95,
/// ADR-0112).
pub(crate) const COMMON_WORDS_PASSAGES: usize = 20_000;

/// Default share of the corpus at or above which a term is low-information.
pub(crate) const HIGH_DF_RATIO: f64 = 0.50;

/// Share of the passages at or above which a function word of the list leaves
/// a query (ADR-0104). A rarer one still helps the ranking.
const FUNCTION_WORD_DROP_RATIO: f64 = 0.10;

/// Share of the passages at or above which a function word of the list is
/// searched as a whole word (ADR-0104). Nobody means the words that start with
/// it. A rarer one may be a real word in this index.
const FUNCTION_WORD_WHOLE_RATIO: f64 = 0.01;

/// Raise it when [`common_terms`] selects other terms from the same numbers and
/// the same list. The list, the ratios, and the limits need no help: they are
/// part of [`rules_version`].
const RULES_REVISION: u32 = 1;

/// The public name of the set in [`crate::DerivedSet`].
pub(crate) const COMMON_TERMS: &str = "common_terms";

/// The version of the rules that make a set (SPEC-0006-R44): whatever can give
/// another set for the same index.
fn rules_version(df_ratio: f64, min_passages: u64) -> String {
    let mut rules = format!(
        "{COMMON_TERMS} revision={RULES_REVISION} high_df={df_ratio} \
         function_word_drop={FUNCTION_WORD_DROP_RATIO} \
         function_word_whole={FUNCTION_WORD_WHOLE_RATIO} \
         wide_prefix={WIDE_PREFIX_RATIO} min_passages={min_passages}"
    );
    for word in crate::function_words::all() {
        rules.push('\n');
        rules.push_str(word);
    }
    seeky_core::sha256_hex_bytes(rules.as_bytes())
}

/// When a refresh makes a set again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Refresh {
    /// When the index grew or shrank by 20% (ADR-0070): what the application
    /// does on its own.
    Grown,
    /// When the index has any other number of passages, so that two indexes of
    /// one corpus have equal sets (SPEC-0002-R70).
    Changed,
    /// Always: the text index was written again.
    Forced,
}

/// Limit of a wide short prefix (ADR-0104): the passages of each word that
/// starts with it, added up, as a share of the passages of the index. FTS5
/// reads that many entries for the prefix.
const WIDE_PREFIX_RATIO: f64 = 0.30;

/// The common terms of one lexical instance, folded.
#[derive(Clone, Debug, Default)]
pub(crate) struct CommonTerms {
    /// Terms a plain query drops: a frequent function word, or any term at or
    /// above the high-DF ratio.
    pub(crate) dropped: HashSet<String>,
    /// Terms a plain query searches as whole words and not as prefixes: a
    /// function word that is not dropped, and two or three Latin letters that
    /// too many words start with.
    pub(crate) whole_words: HashSet<String>,
}

/// What the rules for common words leave of a query in the full text.
pub(crate) struct Kept {
    /// For each concept, whether it is searched.
    pub(crate) concepts: Vec<bool>,
    /// For each function word, whether it is searched.
    pub(crate) function_words: Vec<bool>,
    /// Every word of the query is one that a longer query would leave out
    /// (SPEC-0010-R95).
    pub(crate) only_common: bool,
}

impl CommonTerms {
    /// The rules of SPEC-0010-R63 on the words of a query (ADR-0109).
    /// `by_start` says for each concept whether its start is searched, and says
    /// it no more for one that leaves or is searched as a whole word.
    ///
    /// A concept is judged by its first form, the word itself. A code never
    /// leaves and is never narrowed. When no concept would stay, nothing
    /// leaves.
    pub(crate) fn apply(
        &self,
        concepts: &[Concept],
        function_words: &[String],
        by_start: &mut [bool],
    ) -> Kept {
        let has = |set: &HashSet<String>, concept: &Concept| {
            concept.forms.first().is_some_and(|word| set.contains(word))
        };
        let mut stays: Vec<bool> = concepts
            .iter()
            .map(|concept| concept.kind.is_code() || !has(&self.dropped, concept))
            .collect();
        let none_stays = !stays.contains(&true);
        if none_stays {
            stays.fill(true);
        }
        let only_common = none_stays
            && !(concepts.is_empty() && function_words.is_empty())
            && function_words
                .iter()
                .all(|word| self.dropped.contains(word));
        let words_stay: Vec<bool> = function_words
            .iter()
            .map(|word| none_stays || !self.dropped.contains(word))
            .collect();
        let narrowed: Vec<bool> = concepts
            .iter()
            .zip(&stays)
            .zip(by_start.iter())
            .map(|((concept, &stays), &start)| {
                stays && start && !concept.kind.is_code() && has(&self.whole_words, concept)
            })
            .collect();
        // A fragment may not be a word of the index at all. When only fragments
        // are left, the last one, which the user may still be typing, keeps its
        // start, so the query finds what the fragment alone would find.
        let only_fragments = stays
            .iter()
            .zip(&narrowed)
            .all(|(&stays, &narrowed)| !stays || narrowed);
        let spared = narrowed
            .iter()
            .rposition(|&narrowed| narrowed)
            .filter(|_| only_fragments);
        for (index, ((start, &stays), &narrowed)) in
            by_start.iter_mut().zip(&stays).zip(&narrowed).enumerate()
        {
            *start &= stays && (!narrowed || spared == Some(index));
        }

        let pruned_terms = stays
            .iter()
            .chain(&words_stay)
            .filter(|&&stays| !stays)
            .count();
        let whole_word_terms =
            narrowed.iter().filter(|&&narrowed| narrowed).count() - usize::from(spared.is_some());
        if pruned_terms + whole_word_terms > 0 {
            tracing::debug!(
                target: "seeky::store",
                pruned_terms,
                whole_word_terms,
                "common terms rewritten in a lexical query"
            );
        }
        Kept {
            concepts: stays,
            function_words: words_stay,
            only_common,
        }
    }
}

/// One immutable high-DF set of one lexical instance.
#[derive(Debug)]
pub(crate) struct HighDfTerms {
    /// Units the set was built from (the 20% refresh rule).
    pub(crate) units_at_build: u64,
    /// The terms themselves.
    pub(crate) common: CommonTerms,
}

/// On-disk shape of one high-DF memo (ADR-0095).
#[derive(Debug, Deserialize, Serialize)]
struct HighDfMemo {
    /// [`rules_version`] of the build that wrote the row; empty in a row that
    /// is older than the field, which no build accepts.
    #[serde(default)]
    rules: String,
    units_at_build: u64,
    /// Sorted so the row is deterministic and cheap to compare in tests.
    dropped: Vec<String>,
    /// Sorted, like `dropped`.
    whole_words: Vec<String>,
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

/// Read one memo; an absent or corrupt row, or one that other rules made, is
/// simply absent.
fn read_memo(connection: &Connection, instance_id: i64, rules: &str) -> Option<HighDfTerms> {
    let text: Option<String> = connection
        .prepare_cached("SELECT value FROM store_meta WHERE key = ?1")
        .ok()?
        .query_row(params![memo_key(instance_id)], |row| row.get(0))
        .optional()
        .ok()?;
    let memo: HighDfMemo = serde_json::from_str(&text?).ok()?;
    if memo.rules != rules {
        return None;
    }
    Some(HighDfTerms {
        units_at_build: memo.units_at_build,
        common: CommonTerms {
            dropped: memo.dropped.into_iter().collect(),
            whole_words: memo.whole_words.into_iter().collect(),
        },
    })
}

/// Write one memo. The row is derived data: a serialization or write failure
/// is reported to the caller, which logs and keeps the in-memory set.
fn write_memo(
    connection: &Connection,
    instance_id: i64,
    rules: &str,
    terms: &HighDfTerms,
) -> Result<()> {
    let sorted = |terms: &HashSet<String>| {
        let mut sorted: Vec<String> = terms.iter().cloned().collect();
        sorted.sort_unstable();
        sorted
    };
    let Ok(text) = serde_json::to_string(&HighDfMemo {
        rules: rules.to_string(),
        units_at_build: terms.units_at_build,
        dropped: sorted(&terms.common.dropped),
        whole_words: sorted(&terms.common.whole_words),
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
    connection
        .prepare_cached("DELETE FROM store_meta WHERE key = ?1")
        .map_err(crate::error::sqlite_to_store_error)?
        .execute(params![format!("{OLD_MEMO_PREFIX}{instance_id}")])
        .map_err(crate::error::sqlite_to_store_error)?;
    Ok(())
}

/// The in-memory high-DF sets, one per in-SQLite lexical instance.
#[derive(Clone, Debug)]
pub(crate) struct HighDfCache {
    entries: Arc<RwLock<HashMap<i64, Arc<HighDfTerms>>>>,
    df_ratio: f64,
    min_passages: u64,
    /// [`rules_version`] of this build and configuration.
    rules: Arc<str>,
    /// Counts actual `fts5vocab` walks (test seam, `None` in production).
    scans: Option<Arc<AtomicU64>>,
    /// [`COMMON_WORDS_PASSAGES`], or fewer in a test.
    common_words_passages: usize,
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
            rules: rules_version(df_ratio, min_passages).into(),
            scans: None,
            common_words_passages: COMMON_WORDS_PASSAGES,
        }
    }

    /// Read at most `passages` in a search for common words only (test seam).
    pub(crate) fn with_common_words_passages(mut self, passages: usize) -> Self {
        self.common_words_passages = passages;
        self
    }

    /// See [`COMMON_WORDS_PASSAGES`].
    pub(crate) fn common_words_passages(&self) -> usize {
        self.common_words_passages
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

    /// The version of the rules that made every set of this cache.
    pub(crate) fn rules(&self) -> &str {
        &self.rules
    }

    /// Whether each active instance has the set that its present number of
    /// passages gives (SPEC-0002-R70). An index too small for a set needs none.
    pub(crate) fn is_current(&self, connection: &Connection) -> Result<bool> {
        if !self.is_enabled() {
            return Ok(true);
        }
        Ok(active_lexical_instances(connection)?
            .into_iter()
            .all(|(instance_id, units)| {
                units < self.min_passages || self.cached_units(instance_id) == Some(units)
            }))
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
    /// A memo is used only when the rules of this build made it, its instance
    /// still serves text, and the corpus moved by less than the ADR-0070 20%
    /// band. Anything else is left for the asynchronous warm; a missing,
    /// corrupt, or stale row never fails the open. Returns the number of memos
    /// published.
    pub(crate) fn load_persisted(&self, connection: &Connection) -> Result<usize> {
        if !self.is_enabled() {
            return Ok(0);
        }
        let mut loaded = 0;
        for (instance_id, units) in active_lexical_instances(connection)? {
            if units < self.min_passages {
                continue;
            }
            let Some(memo) = read_memo(connection, instance_id, &self.rules) else {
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
        self.refresh_instance(connection, instance_id, units, Refresh::Grown)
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
        self.refresh_instance(connection, instance_id, units, Refresh::Forced)
    }

    fn refresh_instance(
        &self,
        connection: &Connection,
        instance_id: i64,
        units: u64,
        refresh: Refresh,
    ) -> Result<bool> {
        if !self.is_enabled() || units < self.min_passages {
            if let Ok(mut entries) = self.entries.write() {
                entries.remove(&instance_id);
            }
            return Ok(false);
        }
        if let Some(built) = self.cached_units(instance_id) {
            let keep = match refresh {
                Refresh::Grown => within_growth_band(units, built),
                Refresh::Changed => units == built,
                Refresh::Forced => false,
            };
            if keep {
                return Ok(false);
            }
        }
        if let Some(scans) = &self.scans {
            scans.fetch_add(1, Ordering::Relaxed);
        }
        let common = common_terms(connection, instance_id, units, self.df_ratio)?;
        let (dropped, whole_words) = (common.dropped.len(), common.whole_words.len());
        let built = HighDfTerms {
            units_at_build: units,
            common,
        };
        // The memo is derived data: a write failure keeps the in-memory set
        // and only costs the next process one rebuild.
        if let Err(error) = write_memo(connection, instance_id, &self.rules, &built) {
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
            dropped,
            whole_words,
            "high-DF term cache refreshed"
        );
        Ok(true)
    }

    /// Refresh every active text generation's lexical instance.
    pub(crate) fn refresh_active(&self, connection: &Connection, refresh: Refresh) -> Result<()> {
        if !self.is_enabled() {
            return Ok(());
        }
        for (instance_id, units) in active_lexical_instances(connection)? {
            self.refresh_instance(connection, instance_id, units, refresh)?;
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

    /// The number of passages that one instance's cached set was built from.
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
            .prepare("SELECT key FROM store_meta WHERE key GLOB 'high_df_v[12]:*'")
            .map_err(crate::error::sqlite_to_store_error)?;
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(crate::error::sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(crate::error::sqlite_to_store_error)?
    };
    for key in stale {
        // An old memo has no id here, so it goes too.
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

/// The passages of the words that share one short prefix, added up while the
/// vocabulary is read in term order.
struct PrefixSum {
    /// Characters of the prefix.
    length: usize,
    prefix: String,
    /// The sum over all words with the prefix.
    passages: i64,
    /// The passages with the prefix itself as a word.
    whole_word: i64,
}

impl PrefixSum {
    fn new(length: usize) -> Self {
        Self {
            length,
            prefix: String::new(),
            passages: 0,
            whole_word: 0,
        }
    }

    /// Add one term; a term with another prefix first closes the current one.
    fn add(&mut self, term: &str, passages: i64, wide: i64, found: &mut HashSet<String>) {
        // Letters of the Latin script only: in Korean or Chinese, two
        // characters are a word, and its forms begin with them.
        let Some(prefix) = term.get(..self.length).filter(|prefix| prefix.is_ascii()) else {
            return;
        };
        if prefix != self.prefix {
            self.close(wide, found);
            self.prefix.push_str(prefix);
        }
        self.passages = self.passages.saturating_add(passages);
        if term.len() == self.length {
            self.whole_word = passages;
        }
    }

    /// Report the current prefix when it is wide, and when the whole word
    /// saves at least half of it. A real word such as `lei` keeps its forms.
    fn close(&mut self, wide: i64, found: &mut HashSet<String>) {
        if !self.prefix.is_empty() && self.passages >= wide && self.whole_word <= self.passages / 2
        {
            found.insert(self.prefix.clone());
        }
        self.prefix.clear();
        self.passages = 0;
        self.whole_word = 0;
    }
}

/// Read the common terms of one instance through `fts5vocab` row mode.
///
/// `fts5vocab(main, <table>, 'row')` is created in the `temp` schema so the
/// main database is never modified. The syntax is the only cross-schema form
/// SQLite accepts for a `temp` vocabulary table; it is verified by the unit
/// test below. The vocabulary is read once, in term order, so the words with
/// the same prefix are neighbours.
fn common_terms(
    connection: &Connection,
    instance_id: i64,
    units: u64,
    df_ratio: f64,
) -> Result<CommonTerms> {
    let high_df = threshold_for(units, df_ratio);
    let function_word_dropped = threshold_for(units, FUNCTION_WORD_DROP_RATIO);
    let function_word_whole = threshold_for(units, FUNCTION_WORD_WHOLE_RATIO);
    let wide = threshold_for(units, WIDE_PREFIX_RATIO);
    let table = crate::db::lexical_table_name(instance_id);
    let vocab = format!("temp.seeky_high_df_{instance_id}");
    connection
        .execute_batch(&format!(
            "DROP TABLE IF EXISTS {vocab};
             CREATE VIRTUAL TABLE {vocab} USING fts5vocab(main, {table}, 'row');"
        ))
        .map_err(crate::error::sqlite_to_store_error)?;
    let result = (|| -> Result<CommonTerms> {
        let mut statement = connection
            .prepare(&format!("SELECT term, doc FROM {vocab} ORDER BY term"))
            .map_err(crate::error::sqlite_to_store_error)?;
        let mut rows = statement
            .query([])
            .map_err(crate::error::sqlite_to_store_error)?;
        let mut common = CommonTerms::default();
        let mut prefixes = [PrefixSum::new(2), PrefixSum::new(3)];
        while let Some(row) = rows.next().map_err(crate::error::sqlite_to_store_error)? {
            let documents: i64 = row.get(1).map_err(crate::error::sqlite_to_store_error)?;
            // FTS5 cuts a very long token at a byte limit, so a term may not
            // be valid text. No query contains one.
            let Ok(term) = row
                .get_ref(0)
                .map_err(crate::error::sqlite_to_store_error)?
                .as_str()
            else {
                continue;
            };
            for prefix in &mut prefixes {
                prefix.add(term, documents, wide, &mut common.whole_words);
            }
            let function_word =
                documents >= function_word_whole && crate::function_words::is_function_word(term);
            if documents >= high_df || (function_word && documents >= function_word_dropped) {
                common.dropped.insert(term.to_string());
            } else if function_word {
                common.whole_words.insert(term.to_string());
            }
        }
        for prefix in &mut prefixes {
            prefix.close(wide, &mut common.whole_words);
        }
        Ok(common)
    })();
    let _ = connection.execute_batch(&format!("DROP TABLE IF EXISTS {vocab};"));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{ConceptKind, LexicalQuery, WordStart};

    fn common(dropped: &[&str], whole_words: &[&str]) -> CommonTerms {
        let set = |terms: &[&str]| terms.iter().map(|term| (*term).to_string()).collect();
        CommonTerms {
            dropped: set(dropped),
            whole_words: set(whole_words),
        }
    }

    /// The concepts of plain words, each with its start searched.
    fn typed(words: &str) -> Vec<Concept> {
        LexicalQuery::of_words(words, WordStart::Typing).concepts
    }

    fn code(word: &str) -> Concept {
        Concept {
            word: word.to_string(),
            forms: vec![word.to_string()],
            kind: ConceptKind::Code,
            start: WordStart::Never,
        }
    }

    /// The words that stay, and those of them whose start is still searched.
    /// The start of every concept that is not a code is searched before.
    fn applied<'a>(
        common: &CommonTerms,
        concepts: &'a [Concept],
        function_words: &[&'a str],
    ) -> (Vec<&'a str>, Vec<&'a str>) {
        let words: Vec<String> = function_words.iter().map(|w| (*w).to_string()).collect();
        let mut by_start: Vec<bool> = concepts.iter().map(|c| !c.kind.is_code()).collect();
        let kept = common.apply(concepts, &words, &mut by_start);
        let stays = concepts
            .iter()
            .zip(&kept.concepts)
            .filter(|(_, stays)| **stays)
            .map(|(concept, _)| concept.word.as_str());
        let words_stay = function_words
            .iter()
            .zip(&kept.function_words)
            .filter(|(_, stays)| **stays)
            .map(|(word, _)| *word);
        let start = concepts
            .iter()
            .zip(&by_start)
            .filter(|(_, start)| **start)
            .map(|(concept, _)| concept.word.as_str());
        (stays.chain(words_stay).collect(), start.collect())
    }

    // SPEC-0010-R63 / ADR-0104: a function word leaves at any length, a content
    // word of the same length stays.
    #[test]
    fn function_words_common_in_the_corpus_leave_the_query() {
        let common = common(&["de", "da", "no", "depois", "durante"], &["de", "no"]);
        let concepts = typed("campos lei");
        let (stays, start) = applied(&common, &concepts, &["no", "depois", "de", "durante"]);
        assert_eq!(stays, ["campos", "lei"]);
        assert_eq!(start, ["campos", "lei"]);
    }

    // SPEC-0010-R63 / ADR-0104.
    #[test]
    fn a_short_fragment_with_a_wide_prefix_becomes_a_whole_word() {
        let common = common(&["de"], &["de", "con", "co"]);
        let concepts = typed("laser con");
        let (stays, start) = applied(&common, &concepts, &["de"]);
        assert_eq!(stays, ["laser", "con"]);
        assert_eq!(start, ["laser"]);
        // A fragment may be no word at all: with nothing else left, the last
        // one keeps its start, as in a query of this fragment alone.
        for (words, expected) in [("de con", "con"), ("co con", "con"), ("con co", "co")] {
            let concepts = typed(words);
            assert_eq!(applied(&common, &concepts, &[]).1, [expected], "{words}");
        }
        // One single word is what the user is still typing: it keeps its start.
        assert_eq!(applied(&common, &typed("con"), &[]).1, ["con"]);
        // Beside a code, the fragment is not all that is left.
        let concepts = [code("inv2024"), typed("con").remove(0)];
        let (stays, start) = applied(&common, &concepts, &["de"]);
        assert_eq!(stays, ["inv2024", "con"]);
        assert_eq!(start, [""; 0]);
    }

    // SPEC-0010-R63 / ADR-0104: nothing is dropped, only the wide prefixes are
    // narrowed.
    #[test]
    fn a_query_of_common_words_only_keeps_every_word() {
        let common = common(&["de", "para", "que"], &["de"]);
        let concepts = typed("para que de");
        let (stays, start) = applied(&common, &concepts, &[]);
        assert_eq!(stays, ["para", "que", "de"]);
        assert_eq!(start, ["para", "que"]);
        // A function word beside them is not dropped either.
        let concepts = typed("para");
        assert_eq!(applied(&common, &concepts, &["de"]).0, ["para", "de"]);
    }

    // SPEC-0010-R63 / ADR-0070: common words leave a natural-language query
    // while the content words stay, at any length and with all their forms.
    #[test]
    fn high_df_pruning_skips_common_or_terms_when_content_terms_remain() {
        let common = common(&["de", "o", "the", "documento"], &[]);
        let concepts = typed("documento contrato");
        let (stays, start) = applied(&common, &concepts, &["de", "o", "the"]);
        assert_eq!(stays, ["contrato"]);
        assert_eq!(start, ["contrato"]);
        // A function word that is not common enough stays.
        assert_eq!(
            applied(&common, &concepts, &["sobre"]).0,
            ["contrato", "sobre"]
        );
    }

    // SPEC-0010-R63 / ADR-0070: an all-high-DF query keeps every word; search
    // never turns into an empty constraint.
    #[test]
    fn high_df_pruning_keeps_all_terms_when_every_term_is_high_df() {
        let common = common(&["de", "o", "documento"], &[]);
        let concepts = typed("documento o");
        let (stays, start) = applied(&common, &concepts, &["de"]);
        assert_eq!(stays, ["documento", "o", "de"]);
        assert_eq!(start, ["documento", "o"]);
    }

    // SPEC-0010-R63 / R70: a code never leaves and keeps the start that it has,
    // whatever the sets say; the other words follow the rules.
    #[test]
    fn high_df_pruning_never_alters_phrases_boolean_or_identifiers() {
        let common = common(&["e 3123", "inv2024", "de", "contrato"], &["inv2024"]);
        let mut being_typed = code("inv2024");
        being_typed.start = WordStart::Typing;
        let mut concepts = vec![being_typed, code("e 3123")];
        concepts.extend(typed("contrato fatura"));
        let mut by_start = vec![true, false, true, true];
        let kept = common.apply(&concepts, &["de".to_string()], &mut by_start);
        assert_eq!(kept.concepts, [true, true, false, true]);
        assert_eq!(kept.function_words, [false]);
        assert_eq!(by_start, [true, false, false, true]);
    }

    proptest::proptest! {
        // SPEC-0010-R63: any words and any sets: codes stay, some concept
        // stays, only common words leave, and no start is added.
        #[test]
        fn high_df_pruning_is_total_and_preserves_eligibility(
            words in proptest::collection::vec(("[a-c]{1,3}", proptest::bool::ANY, proptest::bool::ANY), 0..8),
            function_words in proptest::collection::vec("[a-c]{1,3}", 0..4),
            dropped in proptest::collection::hash_set("[a-c]{1,3}", 0..12),
            whole_words in proptest::collection::hash_set("[a-c]{1,3}", 0..12),
        ) {
            let concepts: Vec<Concept> = words
                .iter()
                .map(|(word, is_code, _)| {
                    let mut concept = typed(word).remove(0);
                    if *is_code {
                        concept.kind = ConceptKind::Code;
                    }
                    concept
                })
                .collect();
            let before: Vec<bool> = words.iter().map(|(_, _, start)| *start).collect();
            let mut by_start = before.clone();
            let common = CommonTerms { dropped, whole_words };
            let kept = common.apply(&concepts, &function_words, &mut by_start);
            proptest::prop_assert_eq!(kept.concepts.len(), concepts.len());
            proptest::prop_assert_eq!(kept.function_words.len(), function_words.len());
            proptest::prop_assert!(concepts.is_empty() || kept.concepts.contains(&true));
            for (index, concept) in concepts.iter().enumerate() {
                let stays = kept.concepts[index];
                proptest::prop_assert!(stays || !concept.kind.is_code());
                proptest::prop_assert!(stays || common.dropped.contains(&concept.forms[0]));
                proptest::prop_assert!(!by_start[index] || (before[index] && stays));
            }
            for (word, stays) in function_words.iter().zip(&kept.function_words) {
                proptest::prop_assert!(*stays || common.dropped.contains(word));
            }
        }
    }

    /// Release-only evidence for ADR-0070: a natural-language query with a word
    /// that every passage has reads the whole corpus; without it, only the
    /// passages of the content words are read.
    ///
    /// Run with:
    /// `cargo test --release -p seeky-store --lib high_df_pruning_microbenchmark -- --ignored --nocapture`
    #[test]
    #[ignore = "release microbenchmark; run explicitly with --release --ignored"]
    #[allow(clippy::print_stdout)]
    fn high_df_pruning_microbenchmark() {
        use std::time::Instant;
        let connection = Connection::open_in_memory().expect("in-memory sqlite");
        connection
            .execute_batch(
                "CREATE VIRTUAL TABLE bench_fts USING fts5(
                   text, content='', contentless_delete=1,
                   tokenize='unicode61 remove_diacritics 2'
                 );
                 BEGIN;",
            )
            .expect("bench schema");
        {
            let mut insert = connection
                .prepare("INSERT INTO bench_fts(rowid, text) VALUES (?1, ?2)")
                .expect("insert");
            for rowid in 1_i64..=190_000 {
                let text = if rowid % 100 == 0 {
                    format!("documento {rowid} de contrato anual")
                } else {
                    format!("documento {rowid} de rotina")
                };
                insert.execute(params![rowid, text]).expect("bench row");
            }
        }
        connection.execute_batch("COMMIT;").expect("commitbench");
        crate::evidence::register(&connection).expect("function");

        let concepts = typed("contrato");
        let kept = common(&["de"], &[]).apply(&concepts, &["de".to_string()], &mut [true]);
        assert_eq!(
            (kept.concepts, kept.function_words),
            (vec![true], vec![false])
        );

        let run = |expression: &str, concept_of: &[u8]| -> Vec<u128> {
            let mut samples = Vec::with_capacity(30);
            for _ in 0..30 {
                let started = Instant::now();
                let phrases = crate::evidence::Phrases {
                    expression,
                    concept_of,
                };
                let found = crate::evidence::read(&connection, "bench_fts", &phrases)
                    .expect("bench query")
                    .scores(seeky_core::Bm25Parameters::FTS5_DEFAULT, || false);
                let elapsed = started.elapsed().as_micros();
                assert!(!found.is_empty());
                samples.push(elapsed);
            }
            samples
        };
        let original = ("\"de\" OR \"contrato\"*", &[1_u8, 0][..]);
        let pruned = ("\"contrato\"*", &[0_u8][..]);
        // Warm the page cache before timing.
        let _ = run(original.0, original.1);
        let _ = run(pruned.0, pruned.1);
        let mut baseline = run(original.0, original.1);
        let mut improved = run(pruned.0, pruned.1);
        baseline.sort_unstable();
        improved.sort_unstable();
        let baseline_median = baseline[baseline.len() / 2];
        let improved_median = improved[improved.len() / 2];
        println!(
            "high_df_pruning_microbenchmark: 190k passages, unpruned p50 {baseline_median} us, pruned p50 {improved_median} us, ratio {:.2}x",
            baseline_median as f64 / improved_median.max(1) as f64
        );
        assert!(
            improved_median < baseline_median,
            "pruning must reduce the postings walk (baseline {baseline_median} us, pruned {improved_median} us)"
        );
    }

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

    /// The words in at least `documents` passages, listed or not: 1% is below
    /// the limit of a function word.
    fn dropped_at(connection: &Connection, documents: u64) -> HashSet<String> {
        common_terms(connection, 1, documents * 100, 0.01)
            .expect("common terms")
            .dropped
    }

    // SPEC-0006-R44 / SPEC-0010-R63: fts5vocab reports the exact per-term
    // document frequencies without walking the postings lists.
    // SPEC-0006-R44: the version of a stored set is a hash of the rules and of
    // the words. A change of the words or of their order rebuilds every set.
    #[test]
    fn the_stored_version_of_the_rules_is_pinned() {
        assert_eq!(
            rules_version(HIGH_DF_RATIO, MIN_PASSAGES_FOR_PRUNING),
            "67521cba9669d77aa7ce53aeb7abcf4e14ce35d508910db8ade1efbd6c72c5f5"
        );
    }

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

        let terms = dropped_at(&connection, 2);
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
            ("de", 3_u64),
            ("gato", 3),
            ("o", 2),
            ("cafe", 1),
            ("cao", 2),
        ] {
            let threshold = if expected >= 3 { 3 } else { expected };
            let filtered = dropped_at(&connection, threshold);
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
        let after = dropped_at(&connection, 2);
        assert!(after.contains("gato"));
        assert!(!after.contains("cao"));
    }

    /// 100 passages, all with `documento`; the others as counted.
    fn mixed_language_database() -> Connection {
        let connection = Connection::open_in_memory().expect("in-memory sqlite");
        connection
            .execute_batch(
                "CREATE TABLE store_meta(key TEXT PRIMARY KEY, value TEXT);
                 CREATE VIRTUAL TABLE lexical_fts_1 USING fts5(
                   text, content='', contentless_delete=1,
                   tokenize='unicode61 remove_diacritics 2'
                 );",
            )
            .expect("schema");
        for rowid in 1..=300_i64 {
            let mut text = String::from("documento");
            // In 26% of the passages, like `de` in a real mixed index.
            if rowid % 4 == 0 {
                text.push_str(" de não");
            }
            // A function word in 3% of the passages.
            if rowid % 30 == 1 {
                text.push_str(" sobre");
            }
            // One function word of the list that this index does not use.
            if rowid == 7 {
                text.push_str(" upon");
            }
            // Many different words with one short start, none of them common.
            match rowid % 10 {
                0..=1 => text.push_str(" contrato"),
                2..=3 => text.push_str(" confinamento con"),
                4 => text.push_str(" laser"),
                _ => {}
            }
            connection
                .execute(
                    "INSERT INTO lexical_fts_1(rowid, text) VALUES (?1, ?2)",
                    params![rowid, text],
                )
                .expect("row");
        }
        connection
    }

    // SPEC-0010-R63 / ADR-0104: no word of a mixed-language index reaches 50%,
    // so the list and the corpus decide together.
    #[test]
    fn a_function_word_that_is_rare_in_the_corpus_stays() {
        let connection = mixed_language_database();
        let common = common_terms(&connection, 1, 300, HIGH_DF_RATIO).expect("common terms");
        let mut dropped: Vec<&str> = common.dropped.iter().map(String::as_str).collect();
        dropped.sort_unstable();
        // `documento` is the 50% rule; `upon` is in 1 of 300 passages.
        assert_eq!(dropped, ["de", "documento", "nao"]);
        let mut whole: Vec<&str> = common.whole_words.iter().map(String::as_str).collect();
        whole.sort_unstable();
        // `co` and `con`: contrato 20%, confinamento 20%, con 20%. Not `la`.
        // `sobre` is a function word below the 10% that a dropped one needs.
        assert_eq!(whole, ["co", "con", "do", "doc", "sobre"]);
    }

    // SPEC-0010-R63 / ADR-0104: a short word that is common itself keeps the
    // words formed from it, and so does a word of another script.
    #[test]
    fn a_short_word_common_by_itself_stays_a_prefix() {
        let mut found = HashSet::new();
        let mut sum = PrefixSum::new(3);
        for (term, passages) in [
            ("lei", 60),
            ("leis", 20),
            ("leitura", 10),
            ("pro", 5),
            ("processo", 40),
            ("projeto", 40),
            ("한국", 50),
            ("한국의", 40),
        ] {
            sum.add(term, passages, 30, &mut found);
        }
        sum.close(30, &mut found);
        assert_eq!(found, HashSet::from(["pro".to_string()]));
    }

    // SPEC-0006-R44: the row of ADR-0070 goes when the new one is written.
    #[test]
    fn an_old_memo_is_replaced() {
        let connection = mixed_language_database();
        connection
            .execute(
                "INSERT INTO store_meta VALUES ('high_df_v1:1', '{\"units_at_build\":300,\"terms\":[]}')",
                [],
            )
            .expect("old memo");
        let cache = HighDfCache::new(HIGH_DF_RATIO, 1);
        assert!(
            read_memo(&connection, 1, cache.rules()).is_none(),
            "the old row is not read"
        );
        assert!(cache.maybe_refresh(&connection, 1, 300).expect("refresh"));
        let keys: Vec<String> = connection
            .prepare("SELECT key FROM store_meta")
            .expect("prepare")
            .query_map([], |row| row.get(0))
            .expect("query")
            .collect::<rusqlite::Result<_>>()
            .expect("keys");
        assert_eq!(keys, ["high_df_v2:1"]);
        let memo = read_memo(&connection, 1, cache.rules()).expect("new memo");
        assert_eq!(memo.units_at_build, 300);
        assert!(memo.common.dropped.contains("de"));
        assert!(memo.common.whole_words.contains("con"));
    }

    // SPEC-0006-R44: a set belongs to the rules that made it. A row of other
    // rules, or of a build before the rules had a version, is made again.
    #[test]
    fn a_memo_of_other_rules_is_rebuilt() {
        let connection = cache_database();
        connection
            .execute_batch("CREATE TABLE store_meta(key TEXT PRIMARY KEY, value TEXT);")
            .expect("memo table");
        let loaded = |ratio: f64| {
            HighDfCache::new(ratio, 1)
                .load_persisted(&connection)
                .expect("load")
        };
        let cache = HighDfCache::new(HIGH_DF_RATIO, 1);
        assert_ne!(cache.rules(), HighDfCache::new(0.9, 1).rules());
        assert_ne!(cache.rules(), HighDfCache::new(HIGH_DF_RATIO, 2).rules());

        HighDfCache::new(0.9, 1)
            .refresh_active(&connection, Refresh::Grown)
            .expect("other rules");
        assert_eq!(loaded(0.9), 1);
        assert_eq!(
            loaded(HIGH_DF_RATIO),
            0,
            "the units are equal, not the rules"
        );
        assert!(!cache.is_current(&connection).expect("state"));

        cache
            .refresh_active(&connection, Refresh::Grown)
            .expect("rebuild");
        assert!(cache.is_current(&connection).expect("state"));
        assert_eq!(loaded(HIGH_DF_RATIO), 1);
        assert_eq!(loaded(0.9), 0);

        connection
            .execute(
                "UPDATE store_meta SET value = json_remove(value, '$.rules')",
                [],
            )
            .expect("a row without rules");
        assert_eq!(loaded(HIGH_DF_RATIO), 0);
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
        cache
            .refresh_active(&connection, Refresh::Grown)
            .expect("refresh active");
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
        assert!(
            !cache
                .terms_for(1)
                .expect("cached")
                .common
                .dropped
                .is_empty()
        );
        connection
            .execute("DELETE FROM lexical_fts_1", [])
            .expect("empty the table");
        assert!(
            !cache.maybe_refresh(&connection, 1, 4).expect("growth band"),
            "the same unit count stays inside the growth band"
        );
        assert!(
            !cache
                .terms_for(1)
                .expect("still cached")
                .common
                .dropped
                .is_empty(),
            "the unforced call keeps the stale set"
        );
        assert!(
            cache
                .maybe_refresh_forced(&connection, 1, 4)
                .expect("forced"),
            "the forced call rebuilds"
        );
        assert!(
            cache
                .terms_for(1)
                .expect("cached")
                .common
                .dropped
                .is_empty()
        );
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
