//! The names of files: the two scans of the `sql-filename` backend, the parser
//! of a query over names, the score of a name, and the table of names with its
//! cache (SPEC-0006-R45, R57, R72).

use crate::Result;
use crate::error::sqlite_to_store_error;
use crate::index::{MAX_INLINE_FILE_BINDS, SharedConnection, push_file_predicate};
use rusqlite::Connection;
use seeky_core::{FileId, FileSet, NameHit, PassageId, UnitRef};
use std::num::NonZeroI64;
use unicode_normalization::UnicodeNormalization;

/// The filename scan: every file with its ordinal-0 passage. The file
/// predicate is appended; matching and ordering happen in Rust.
const FILENAME_SCAN_SQL: &str = "SELECT f.id, f.title, f.path, f.modified, p.id
     FROM passages p
     JOIN files f ON f.id = p.file_id
     WHERE p.ordinal = 0";

/// Filename/path candidates as files, optionally filtered before `limit`.
///
/// The as-built order is the PoC's: whole `modified` seconds descending, then
/// title, then the ordinal-0 passage id. Files written in the same second keep
/// the title/id order, so the candidate set and RRF ranks do not shift
/// (SPEC-0006-R23, the WP-1.8 smoke gate).
///
/// A term matches when it is a substring of the folded title or the folded
/// path. Folding happens here in Rust, never in SQL: SQLite's built-in
/// `lower()` folds ASCII only, so `PRESTAÇÃO` never matched `prestação`. Both
/// sides go through the FTS5-equivalent fold (NFC, Unicode lowercase, Latin
/// diacritics removed), which also makes an NFD path and its NFC spelling the
/// same bytes (SPEC-0006-R45).
pub(crate) fn filename_files(
    conn: &Connection,
    query: &str,
    limit: usize,
    files: Option<&FileSet>,
) -> Result<Vec<(FileId, PassageId)>> {
    let terms = folded_filename_terms(query);
    if terms.is_empty() || limit == 0 || files.is_some_and(FileSet::is_empty) {
        return Ok(Vec::new());
    }
    let cap = limit.clamp(1, 200);
    let inline_files = files.filter(|set| set.len() <= MAX_INLINE_FILE_BINDS);
    let post_filter = files.filter(|set| set.len() > MAX_INLINE_FILE_BINDS);
    // No ORDER BY: SQLite would sort every row before the first match. Rows
    // are filtered here first, and only the matches are put in the as-built
    // order below.
    let mut sql = String::from(FILENAME_SCAN_SQL);
    let mut values = Vec::new();
    if !push_file_predicate(inline_files, "f.id", &mut sql, &mut values) {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let mut rows = statement
        .query(rusqlite::params_from_iter(values.iter()))
        .map_err(sqlite_to_store_error)?;
    // (modified, title, passage id, file id) of every matching file.
    let mut matches: Vec<(i64, String, i64, i64)> = Vec::new();
    let mut title = String::new();
    let mut path = String::new();
    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        let id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
        if let Some(allowed) = post_filter
            && !allowed.contains(FileId(id))
        {
            continue;
        }
        let raw_title = text_column(row, 1)?;
        title.clear();
        path.clear();
        crate::bm25::fold_into(raw_title, &mut title);
        crate::bm25::fold_into(text_column(row, 2)?, &mut path);
        if !terms
            .iter()
            .any(|term| title.contains(term.as_str()) || path.contains(term.as_str()))
        {
            continue;
        }
        let modified: i64 = row.get(3).map_err(sqlite_to_store_error)?;
        let passage: i64 = row.get(4).map_err(sqlite_to_store_error)?;
        matches.push((modified, raw_title.to_owned(), passage, id));
    }
    // `modified DESC, title, p.id`: SQLite's BINARY collation compares bytes,
    // as `str` ordering does.
    let order = |left: &(i64, String, i64, i64), right: &(i64, String, i64, i64)| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
    };
    if matches.len() > cap {
        matches.select_nth_unstable_by(cap - 1, order);
        matches.truncate(cap);
    }
    matches.sort_unstable_by(order);
    let hits = matches
        .into_iter()
        .map(|(_, _, passage, id)| (FileId(id), PassageId(passage)))
        .collect();
    Ok(hits)
}

/// The filename scan for `FilenameScoring::Scored` (SPEC-0006-R57): reads only
/// `title`, root-relative `rel_path`, `ext`, and `modified` — never `files.path`
/// — so root and user home components never match.
///
/// Each file is there once, with or without passages (R72). The first passage of
/// a file is a seek in the partial index of the ordinal 0. The identity is read
/// for the copies of R76.
const FILENAME_SCORED_SCAN_SQL: &str = "SELECT f.id, f.title, f.rel_path, f.ext, f.modified,
            (SELECT MIN(p.id) FROM passages p WHERE p.file_id = f.id AND p.ordinal = 0),
            f.root_id,
            f.content_hash
     FROM files f
     WHERE 1";

/// Maximum unique query terms tracked in the bitmask scorer.
const MAX_SCORED_FILENAME_TERMS: usize = 64;
/// Weight of directory-segment IDF coverage relative to title IDF coverage.
const SCORED_DIR_WEIGHT: f64 = 0.5;
/// Bonus when the folded query stem equals the folded title stem.
const SCORED_STEM_BONUS: f64 = 0.25;
/// Bonus when the query's trailing extension matches the file's extension.
const SCORED_EXT_BONUS: f64 = 0.15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScoredTermMatch {
    /// Numeric term, two-character term, or mixed alphanumeric token: equal token only.
    Exact,
    /// Alphabetic term of three or more characters: equal or prefix token.
    Prefix,
}

#[derive(Debug)]
struct ScoredQueryTerm {
    text: String,
    kind: ScoredTermMatch,
}

#[derive(Debug)]
struct ParsedScoredQuery {
    terms: Vec<ScoredQueryTerm>,
    /// Bitmask of query terms grouped by their first UTF-8 byte for O(1) token rejection.
    by_first_byte: [u64; 256],
    /// Folded basename of the query stem (for exact-stem bonus comparison).
    folded_stem_basename: String,
    /// Lowercase ASCII trailing extension (without leading dot), when present.
    ext: Option<String>,
}

/// Split a trailing `.ext` from `trimmed` when `ext` looks like a file extension
/// (1..=8 ASCII alphanumerics with at least one ASCII letter, preceded by a
/// non-separator, non-whitespace stem character).
fn split_trailing_extension(trimmed: &str) -> (&str, Option<String>) {
    let Some((stem, ext)) = trimmed.rsplit_once('.') else {
        return (trimmed, None);
    };
    if stem.is_empty()
        || ext.is_empty()
        || ext.len() > 8
        || !ext.bytes().all(|b| b.is_ascii_alphanumeric())
        || !ext.bytes().any(|b| b.is_ascii_alphabetic())
    {
        return (trimmed, None);
    }
    let Some(before_dot) = stem.chars().next_back() else {
        return (trimmed, None);
    };
    if before_dot.is_whitespace() || before_dot == '/' || before_dot == '\\' || before_dot == '.' {
        return (trimmed, None);
    }
    (stem, Some(ext.to_ascii_lowercase()))
}

/// How a term matches a token of a name (SPEC-0006-R57).
fn term_match(term: &str) -> ScoredTermMatch {
    if term.chars().count() >= 3 && term.chars().all(char::is_alphabetic) {
        ScoredTermMatch::Prefix
    } else {
        ScoredTermMatch::Exact
    }
}

impl ScoredQueryTerm {
    fn matches(&self, token: &str) -> bool {
        match self.kind {
            ScoredTermMatch::Exact => token == self.text,
            ScoredTermMatch::Prefix => token.starts_with(self.text.as_str()),
        }
    }

    /// Whether a token of the already folded `text` matches.
    fn found_in(&self, text: &str) -> bool {
        text.split(|character: char| !character.is_alphanumeric())
            .any(|token| !token.is_empty() && self.matches(token))
    }
}

/// The words that a name has to hold to hold every word of a query
/// (SPEC-0006-R72).
///
/// Not the terms of the score: a token of one character counts here
/// (`vitamina c`), and a function word does not, unless the query has no other
/// word.
struct NameWords {
    words: Vec<ScoredQueryTerm>,
    /// The extension the query ends in; a name needs it.
    ext: Option<String>,
}

impl NameWords {
    fn of(query: &str) -> Self {
        let (stem, ext) = split_trailing_extension(query.trim());
        let mut folded = String::with_capacity(stem.len());
        crate::bm25::fold_into(stem, &mut folded);
        let tokens = folded
            .split(|character: char| !character.is_alphanumeric())
            .filter(|token| !token.is_empty());
        let mut words: Vec<&str> = tokens
            .clone()
            .filter(|token| !crate::function_words::is_function_word(token))
            .collect();
        if words.is_empty() {
            words = tokens.collect();
        }
        Self {
            words: words
                .into_iter()
                .map(|word| ScoredQueryTerm {
                    text: word.to_owned(),
                    kind: term_match(word),
                })
                .collect(),
            ext,
        }
    }

    /// Whether the title, the extension, and the folders together hold every
    /// word, and the title without the extension at least one. `title` and
    /// `folders` are folded.
    fn all_held_by(&self, title: &str, ext: &str, folders: &str) -> bool {
        if let Some(wanted) = &self.ext
            && !wanted.eq_ignore_ascii_case(ext)
        {
            return false;
        }
        let stem = strip_folded_extension(title.trim(), ext);
        let mut in_title = false;
        for word in &self.words {
            if word.found_in(stem) {
                in_title = true;
            } else if !(word.found_in(folders) || word.text.eq_ignore_ascii_case(ext)) {
                return false;
            }
        }
        in_title
    }
}

fn collect_scored_terms(folded: &str) -> Vec<ScoredQueryTerm> {
    let mut terms: Vec<ScoredQueryTerm> = Vec::new();
    for token in folded.split(|character: char| !character.is_alphanumeric()) {
        // One-character tokens are dropped, except a single decimal digit: it
        // tells numbered siblings apart (`helper 2` vs `helper 12`) and, as a
        // numeric term, matches only an equal whole token (SPEC-0006-R57,
        // ADR-0086).
        let single_digit = token.len() == 1 && token.as_bytes()[0].is_ascii_digit();
        if token.is_empty() || (token.chars().count() < 2 && !single_digit) {
            continue;
        }
        if terms.iter().any(|seen| seen.text == token) {
            continue;
        }
        terms.push(ScoredQueryTerm {
            text: token.to_owned(),
            kind: term_match(token),
        });
        if terms.len() == MAX_SCORED_FILENAME_TERMS {
            break;
        }
    }
    terms
}

fn parse_scored_query(query: &str) -> Option<ParsedScoredQuery> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (stem_raw, mut ext) = split_trailing_extension(trimmed);
    let mut folded_stem = String::with_capacity(stem_raw.len());
    crate::bm25::fold_into(stem_raw, &mut folded_stem);
    let mut terms = collect_scored_terms(&folded_stem);
    if terms.is_empty() && ext.is_some() {
        // Query had only a single-char stem before `.ext` (e.g. "a.pdf"):
        // fall back to folding the full query so the extension token can match.
        folded_stem.clear();
        crate::bm25::fold_into(trimmed, &mut folded_stem);
        terms = collect_scored_terms(&folded_stem);
        ext = None;
    }
    if terms.is_empty() {
        return None;
    }
    let mut by_first_byte = [0_u64; 256];
    for (index, term) in terms.iter().enumerate() {
        if let Some(&first) = term.text.as_bytes().first() {
            by_first_byte[usize::from(first)] |= 1_u64 << index;
        }
    }
    let folded_stem_basename = folded_stem
        .rsplit_once(['/', '\\'])
        .map_or(folded_stem.as_str(), |(_, base)| base)
        .trim()
        .to_owned();
    Some(ParsedScoredQuery {
        terms,
        by_first_byte,
        folded_stem_basename,
        ext,
    })
}

/// Bitmask of query terms matched by tokens of already-folded `text`.
fn match_folded_tokens(folded: &str, query: &ParsedScoredQuery) -> u64 {
    let mut mask = 0_u64;
    let all_bits = if query.terms.len() == 64 {
        u64::MAX
    } else {
        (1_u64 << query.terms.len()) - 1
    };
    for token in folded.split(|character: char| !character.is_alphanumeric()) {
        let Some(&first) = token.as_bytes().first() else {
            continue;
        };
        let mut candidates = query.by_first_byte[usize::from(first)] & !mask;
        while candidates != 0 {
            let index = candidates.trailing_zeros() as usize;
            candidates &= candidates - 1;
            if query.terms[index].matches(token) {
                mask |= 1_u64 << index;
                if mask == all_bits {
                    return mask;
                }
            }
        }
    }
    mask
}

/// Bitmask of query terms that exactly equal a file's lowercase extension.
///
/// `files.title` stores the stem without the extension, so matching `files.ext`
/// at exact token boundary lets queries such as `"Acordo em pdf"` or
/// `"report xlsx"` score matching extensions via the filename's own token
/// (SPEC-0006-R57).
fn match_extension_tokens(file_ext: &str, query: &ParsedScoredQuery) -> u64 {
    if file_ext.is_empty() {
        return 0;
    }
    let mut mask = 0_u64;
    for (index, term) in query.terms.iter().enumerate() {
        if term.text.eq_ignore_ascii_case(file_ext) {
            mask |= 1_u64 << index;
        }
    }
    mask
}

/// Pure normalized `(0, 1]` score for one matched filename candidate
/// (SPEC-0006-R57).
fn compute_scored_filename_score(
    title_mask: u64,
    dir_mask: u64,
    exact_stem: bool,
    ext_match: bool,
    idf: &[f64],
    total_idf: f64,
    has_query_ext: bool,
) -> f32 {
    debug_assert!(total_idf > 0.0);
    let mut title_mass = 0.0_f64;
    let mut bits = title_mask;
    while bits != 0 {
        let index = bits.trailing_zeros() as usize;
        title_mass += idf[index];
        bits &= bits - 1;
    }
    let mut dir_mass = 0.0_f64;
    let mut bits = dir_mask;
    while bits != 0 {
        let index = bits.trailing_zeros() as usize;
        dir_mass += idf[index];
        bits &= bits - 1;
    }
    let mut raw = (title_mass / total_idf) + SCORED_DIR_WEIGHT * (dir_mass / total_idf);
    if exact_stem {
        raw += SCORED_STEM_BONUS;
    }
    if ext_match {
        raw += SCORED_EXT_BONUS;
    }
    let max_raw = 1.0
        + SCORED_DIR_WEIGHT
        + SCORED_STEM_BONUS
        + if has_query_ext { SCORED_EXT_BONUS } else { 0.0 };
    let normalized = (raw / max_raw).clamp(f64::from(f32::MIN_POSITIVE), 1.0);
    normalized as f32
}

#[cfg(test)]
struct ScoredCandidate {
    file_id: i64,
    passage_id: Option<i64>,
    modified: i64,
    title: String,
    folders: String,
    ext: String,
    title_mask: u64,
    dir_mask: u64,
    exact_stem: bool,
    ext_match: bool,
    score: f32,
}

/// Whether two already-folded stems have the exact same alphanumeric token
/// sequence (ignoring punctuation such as `—`, `()`, `_`, or `-`).
fn stem_tokens_equal(left: &str, right: &str) -> bool {
    let mut a = left
        .split(|character: char| !character.is_alphanumeric())
        .filter(|piece| !piece.is_empty());
    let mut b = right
        .split(|character: char| !character.is_alphanumeric())
        .filter(|piece| !piece.is_empty());
    let mut matched_any = false;
    loop {
        match (a.next(), b.next()) {
            (Some(x), Some(y)) if x == y => matched_any = true,
            (None, None) => return matched_any,
            _ => return false,
        }
    }
}

fn strip_folded_extension<'a>(folded_title: &'a str, ext: &str) -> &'a str {
    if ext.is_empty() {
        return folded_title;
    }
    let needed = ext.len() + 1;
    if folded_title.len() > needed
        && folded_title.as_bytes()[folded_title.len() - needed] == b'.'
        && folded_title[folded_title.len() - ext.len()..].eq_ignore_ascii_case(ext)
    {
        &folded_title[..folded_title.len() - needed]
    } else {
        folded_title
    }
}

/// 64-bit Bloom bit for a folded token's first two UTF-8 bytes.
///
/// Every query term has at least two characters (hence at least two UTF-8
/// bytes), and both exact and prefix matches share the first two bytes, so a
/// candidate whose title bloom has zero overlap with the query bloom can be
/// rejected in two instructions with zero false negatives.
#[inline]
fn prefix2_bloom_bit(token: &str) -> u64 {
    let bytes = token.as_bytes();
    if bytes.len() < 2 {
        return 0;
    }
    let hash = (u32::from(bytes[0]).wrapping_mul(31) ^ u32::from(bytes[1]).wrapping_mul(17)) & 63;
    1_u64 << hash
}

fn title_token_bloom(folded_title: &str) -> u64 {
    let mut bloom = 0_u64;
    for token in folded_title.split(|character: char| !character.is_alphanumeric()) {
        if token.len() >= 2 {
            bloom |= prefix2_bloom_bit(token);
        }
    }
    bloom
}

/// The unit of a file in the text path: its first passage, else the file.
fn name_unit(file: FileId, passage: Option<i64>) -> UnitRef {
    passage.map_or(UnitRef::File(file), |id| UnitRef::Passage(PassageId(id)))
}

#[derive(Clone, Copy)]
struct FoldedFileEntry {
    file_id: i64,
    /// `None` for a file without a passage.
    passage_id: Option<NonZeroI64>,
    modified: i64,
    token_bloom: u64,
    folded_title_start: u32,
    folded_title_len: u32,
    raw_title_start: u32,
    raw_title_len: u32,
    dir_id: u32,
    ext_id: u16,
    root: u16,
}

impl FoldedFileEntry {
    #[inline]
    fn folded_title<'a>(&self, arena: &'a str) -> &'a str {
        let start = self.folded_title_start as usize;
        let end = start + self.folded_title_len as usize;
        &arena[start..end]
    }

    #[inline]
    fn raw_title<'a>(&self, arena: &'a str) -> &'a str {
        let start = self.raw_title_start as usize;
        let end = start + self.raw_title_len as usize;
        &arena[start..end]
    }
}

/// Snapshot-pinned in-memory folded filename table for `FilenameScoring::Scored`
/// (ADR-0083 Decision 5 fallback for the 30 ms S1 budget at 100k files).
///
/// Built lazily from one pass over `FILENAME_SCORED_SCAN_SQL` on the reader's
/// own SQLite transaction, keyed by `commit_seq` so every snapshot observes
/// only its committed state (SPEC-0006-R21), and cleared on memory pressure
/// and shutdown.
pub(crate) struct NameTable {
    commit_seq: u64,
    entries: Vec<FoldedFileEntry>,
    folded_titles: String,
    raw_titles: String,
    /// Interned folded `rel_path` directory segments (`dirs[0] == ""`).
    dirs: Vec<String>,
    /// Interned lowercase ASCII file extensions (`exts[0] == ""`).
    exts: Vec<String>,
    /// The folded last component of the path of each root (`roots[0] == ""`).
    roots: Vec<String>,
    /// The files that have copies.
    copies: CopyTable,
}

impl NameTable {
    /// Load every file's folded title, interned directory, and extension from
    /// one pass over the reader's pinned SQLite transaction.
    pub(crate) fn load(conn: &Connection, commit_seq: u64) -> Result<Self> {
        let mut statement = conn
            .prepare(FILENAME_SCORED_SCAN_SQL)
            .map_err(sqlite_to_store_error)?;
        let mut rows = statement.query([]).map_err(sqlite_to_store_error)?;

        let mut entries: Vec<FoldedFileEntry> = Vec::new();
        let mut folded_titles = String::new();
        let mut raw_titles = String::new();
        let mut dirs: Vec<String> = vec![String::new()];
        let mut dir_index: std::collections::HashMap<String, u32> =
            std::collections::HashMap::new();
        let mut exts: Vec<String> = vec![String::new()];
        let mut ext_index: std::collections::HashMap<String, u16> =
            std::collections::HashMap::new();
        let mut dir_buf = String::new();
        let (roots, root_index) = root_names(conn)?;
        // The identity of each entry that has one.
        let mut identities: Vec<(IdentityPrefix, u32)> = Vec::new();

        while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
            let file_id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
            let raw_title = text_column(row, 1)?;
            let rel_path = text_column(row, 2)?;
            let raw_ext = text_column(row, 3)?.trim().trim_start_matches('.');
            let modified: i64 = row.get(4).map_err(sqlite_to_store_error)?;
            let passage_id: Option<i64> = row.get(5).map_err(sqlite_to_store_error)?;
            let passage_id = passage_id.and_then(NonZeroI64::new);
            let root = root_index.get(text_column(row, 6)?).copied().unwrap_or(0);

            let folded_start = folded_titles.len();
            crate::bm25::fold_into(raw_title, &mut folded_titles);
            let folded_len = folded_titles.len() - folded_start;
            let token_bloom = title_token_bloom(&folded_titles[folded_start..]);

            let raw_start = raw_titles.len();
            raw_titles.push_str(raw_title);
            let raw_len = raw_titles.len() - raw_start;

            let dir_part = rel_path.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir);
            let dir_id = if dir_part.is_empty() {
                0
            } else {
                dir_buf.clear();
                crate::bm25::fold_into(dir_part, &mut dir_buf);
                if let Some(&existing) = dir_index.get(dir_buf.as_str()) {
                    existing
                } else if let Ok(next_id) = u32::try_from(dirs.len()) {
                    let owned = dir_buf.clone();
                    dir_index.insert(owned.clone(), next_id);
                    dirs.push(owned);
                    next_id
                } else {
                    0
                }
            };

            let fallback_ext = if raw_ext.is_empty() {
                let basename = rel_path
                    .rsplit_once(['/', '\\'])
                    .map_or(rel_path, |(_, base)| base);
                split_trailing_extension(basename).1
            } else {
                None
            };
            let file_ext = fallback_ext.as_deref().unwrap_or(raw_ext);
            let ext_id = if file_ext.is_empty() {
                0
            } else {
                let lower = file_ext.to_ascii_lowercase();
                if let Some(&existing) = ext_index.get(lower.as_str()) {
                    existing
                } else if let Ok(next_id) = u16::try_from(exts.len()) {
                    ext_index.insert(lower.clone(), next_id);
                    exts.push(lower);
                    next_id
                } else {
                    0
                }
            };

            let Ok(folded_title_start) = u32::try_from(folded_start) else {
                break;
            };
            let Ok(folded_title_len) = u32::try_from(folded_len) else {
                continue;
            };
            let Ok(raw_title_start) = u32::try_from(raw_start) else {
                break;
            };
            let Ok(raw_title_len) = u32::try_from(raw_len) else {
                continue;
            };

            let identity = row
                .get_ref(7)
                .map_err(sqlite_to_store_error)?
                .as_blob_or_null()
                .map_err(|error| sqlite_to_store_error(error.into()))?;
            if let Some(prefix) = crate::db::stored_identity(identity)
                .and_then(|hash| hash.first_chunk::<16>().copied())
                && let Ok(entry) = u32::try_from(entries.len())
            {
                identities.push((prefix, entry));
            }

            entries.push(FoldedFileEntry {
                file_id,
                passage_id,
                modified,
                token_bloom,
                folded_title_start,
                folded_title_len,
                raw_title_start,
                raw_title_len,
                dir_id,
                ext_id,
                root,
            });
        }

        let copies = CopyTable::new(identities, &entries);
        Ok(Self {
            commit_seq,
            entries,
            folded_titles,
            raw_titles,
            dirs,
            exts,
            roots,
            copies,
        })
    }

    /// The files below folders with every one of the chains (SPEC-0010-R74).
    /// A chain is folded folder names, each directly inside the one before.
    pub(crate) fn files_below(&self, chains: &[Vec<String>]) -> FileSet {
        let folders: Vec<FolderMatch> = chains.iter().map(|chain| self.folder(chain)).collect();
        FileSet::new(
            self.entries
                .iter()
                .filter(|entry| folders.iter().all(|folder| folder.holds(entry)))
                .map(|entry| FileId(entry.file_id))
                .collect(),
        )
    }

    /// The files that have the words, one behind the other, in a name: in the
    /// file name, whose extension is a part of it, or in the name of one folder
    /// below the root (SPEC-0010-R75). One word is a phrase of one.
    pub(crate) fn files_with(&self, words: &[String]) -> FileSet {
        if words.is_empty() {
            return FileSet::default();
        }
        let fold = |text: &String| crate::bm25::fold_token(text);
        let words: Vec<String> = words.iter().map(fold).collect();
        let exts: Vec<String> = self.exts.iter().map(fold).collect();
        // Once per interned folder, not per file.
        let in_folder: Vec<bool> = self
            .dirs
            .iter()
            .map(|dir| components(dir).any(|name| holds(crate::bm25::tokens(name), &words)))
            .collect();
        FileSet::new(
            self.entries
                .iter()
                .filter(|entry| {
                    let ext = exts.get(usize::from(entry.ext_id));
                    let file_name = crate::bm25::tokens(entry.folded_title(&self.folded_titles))
                        .chain(crate::bm25::tokens(ext.map_or("", String::as_str)));
                    in_folder.get(entry.dir_id as usize) == Some(&true) || holds(file_name, &words)
                })
                .map(|entry| FileId(entry.file_id))
                .collect(),
        )
    }

    /// Whether a file of the index lies below a folder with this chain.
    pub(crate) fn has_folder(&self, chain: &[String]) -> bool {
        let folder = self.folder(chain);
        self.entries.iter().any(|entry| folder.holds(entry))
    }

    /// One pass over the interned folders and roots, not over the files.
    fn folder(&self, chain: &[String]) -> FolderMatch {
        let Some((first, rest)) = chain.split_first() else {
            return FolderMatch::default();
        };
        FolderMatch {
            below_root: self
                .dirs
                .iter()
                .map(|dir| holds(components(dir), chain))
                .collect(),
            after_root: self
                .dirs
                .iter()
                .map(|dir| starts(components(dir), rest))
                .collect(),
            root: self.roots.iter().map(|root| root == first).collect(),
        }
    }

    /// Every entry of `files` that matches a term of the query, with its score,
    /// in the order of the table. The weight of a term comes from the same
    /// pass (SPEC-0006-R57).
    fn score_entries(
        &self,
        parsed: &ParsedScoredQuery,
        files: Option<&FileSet>,
    ) -> Vec<ScoredEntry> {
        let all_bits = if parsed.terms.len() == 64 {
            u64::MAX
        } else {
            (1_u64 << parsed.terms.len()) - 1
        };
        let query_bloom = parsed
            .terms
            .iter()
            .fold(0_u64, |acc, term| acc | prefix2_bloom_bit(&term.text));

        // Match each unique interned directory string once per query.
        let mut dir_masks: Vec<u64> = Vec::with_capacity(self.dirs.len());
        dir_masks.push(0);
        for dir in self.dirs.iter().skip(1) {
            dir_masks.push(match_folded_tokens(dir, parsed));
        }

        // Match each unique interned extension once per query so queries naming
        // an extension word without a dot (e.g. "report pdf") score it.
        let mut ext_term_masks: Vec<u64> = Vec::with_capacity(self.exts.len());
        ext_term_masks.push(0);
        for ext in self.exts.iter().skip(1) {
            ext_term_masks.push(match_extension_tokens(ext, parsed));
        }

        // Resolve the query extension to an interned id once per query.
        let matching_ext_id: Option<u16> = parsed.ext.as_deref().and_then(|qext| {
            self.exts
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, ext)| ext.as_str() == qext)
                .and_then(|(index, _)| u16::try_from(index).ok())
        });

        let mut total_docs = 0_u64;
        let mut df = [0_u64; MAX_SCORED_FILENAME_TERMS];
        let mut candidates: Vec<ScoredEntry> = Vec::new();

        for (entry_idx, entry) in self.entries.iter().enumerate() {
            if let Some(allowed) = files
                && !allowed.contains(FileId(entry.file_id))
            {
                continue;
            }
            total_docs = total_docs.saturating_add(1);
            let dir_mask = dir_masks[entry.dir_id as usize];
            let raw_title_mask = if (entry.token_bloom & query_bloom) == 0 {
                0
            } else {
                match_folded_tokens(entry.folded_title(&self.folded_titles), parsed)
            };
            let title_mask = raw_title_mask | ext_term_masks[usize::from(entry.ext_id)];
            let matched_any = title_mask | dir_mask;
            if matched_any == 0 {
                continue;
            }
            let mut bits = matched_any;
            while bits != 0 {
                let index = bits.trailing_zeros() as usize;
                df[index] = df[index].saturating_add(1);
                bits &= bits - 1;
            }
            let ext_match = matching_ext_id.is_some_and(|id| id == entry.ext_id);
            let exact_stem = if title_mask == all_bits && !parsed.folded_stem_basename.is_empty() {
                let title_trimmed = entry.folded_title(&self.folded_titles).trim();
                let file_ext = self.exts[usize::from(entry.ext_id)].as_str();
                let title_stem = match parsed.ext.as_deref() {
                    Some(qext) => strip_folded_extension(title_trimmed, qext),
                    None => strip_folded_extension(title_trimmed, file_ext),
                };
                stem_tokens_equal(title_stem, &parsed.folded_stem_basename)
            } else {
                false
            };
            candidates.push(ScoredEntry {
                entry_idx,
                title_mask,
                dir_mask,
                exact_stem,
                ext_match,
                score: 0.0,
            });
        }

        let doc_count = total_docs as f64;
        let term_count = parsed.terms.len();
        let mut idf = [0.0_f64; MAX_SCORED_FILENAME_TERMS];
        let mut total_idf = 0.0_f64;
        for index in 0..term_count {
            let value = ((doc_count + 1.0) / (df[index] as f64 + 1.0)).ln() + 1.0;
            idf[index] = value;
            total_idf += value;
        }

        let has_query_ext = parsed.ext.is_some();
        for candidate in &mut candidates {
            candidate.score = compute_scored_filename_score(
                candidate.title_mask,
                candidate.dir_mask,
                candidate.exact_stem,
                candidate.ext_match,
                &idf[..term_count],
                total_idf,
                has_query_ext,
            );
        }
        candidates
    }

    /// Run `FilenameScoring::Scored` entirely in memory against this snapshot.
    pub(crate) fn search(
        &self,
        query: &str,
        limit: usize,
        files: Option<&FileSet>,
    ) -> Vec<NameHit> {
        if limit == 0 || files.is_some_and(FileSet::is_empty) || self.entries.is_empty() {
            return Vec::new();
        }
        let Some(parsed) = parse_scored_query(query) else {
            return Vec::new();
        };
        let cap = limit.clamp(1, 200);
        let mut candidates = self.score_entries(&parsed, files);

        let order = |left: &ScoredEntry, right: &ScoredEntry| {
            let left_entry = &self.entries[left.entry_idx];
            let right_entry = &self.entries[right.entry_idx];
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| right_entry.modified.cmp(&left_entry.modified))
                .then_with(|| {
                    left_entry
                        .raw_title(&self.raw_titles)
                        .cmp(right_entry.raw_title(&self.raw_titles))
                })
                .then_with(|| left_entry.file_id.cmp(&right_entry.file_id))
        };
        if candidates.len() > cap {
            candidates.select_nth_unstable_by(cap - 1, order);
            candidates.truncate(cap);
        }
        candidates.sort_unstable_by(order);

        // Asked of the hits only: it reads the name a second time.
        let words = NameWords::of(query);
        candidates
            .into_iter()
            .map(|candidate| {
                let entry = &self.entries[candidate.entry_idx];
                let file = FileId(entry.file_id);
                NameHit {
                    file,
                    unit: name_unit(file, entry.passage_id.map(NonZeroI64::get)),
                    score: candidate.score,
                    every_word: words.all_held_by(
                        entry.folded_title(&self.folded_titles),
                        &self.exts[usize::from(entry.ext_id)],
                        &self.dirs[entry.dir_id as usize],
                    ),
                }
            })
            .collect()
    }
}

/// Which interned folders and roots a chain of folder names fits.
#[derive(Default)]
struct FolderMatch {
    /// Per folder: the chain stands in the path below the root.
    below_root: Vec<bool>,
    /// Per folder: its path starts with what follows the first name.
    after_root: Vec<bool>,
    /// Per root: its name is the first name.
    root: Vec<bool>,
}

impl FolderMatch {
    fn holds(&self, entry: &FoldedFileEntry) -> bool {
        let dir = entry.dir_id as usize;
        let is = |found: &[bool], index: usize| found.get(index).copied().unwrap_or(false);
        is(&self.below_root, dir)
            || (is(&self.root, usize::from(entry.root)) && is(&self.after_root, dir))
    }
}

/// The names of an interned folder path, the outermost first.
fn components(dir: &str) -> impl Iterator<Item = &str> + Clone {
    dir.split(['/', '\\']).filter(|name| !name.is_empty())
}

/// Whether `words` are the first items of `items`.
fn starts<'a>(mut items: impl Iterator<Item = &'a str>, words: &[String]) -> bool {
    words.iter().all(|word| items.next() == Some(word.as_str()))
}

/// Whether `words` stand one behind the other somewhere in `items`.
fn holds<'a>(mut items: impl Iterator<Item = &'a str> + Clone, words: &[String]) -> bool {
    loop {
        if starts(items.clone(), words) {
            return true;
        }
        if items.next().is_none() {
            return false;
        }
    }
}

/// The folded name of each root, and the index of each root ID. The name is the
/// last component of its path; index 0 is no name.
fn root_names(conn: &Connection) -> Result<(Vec<String>, std::collections::HashMap<String, u16>)> {
    let mut statement = conn
        .prepare("SELECT id, path FROM roots")
        .map_err(sqlite_to_store_error)?;
    let mut rows = statement.query([]).map_err(sqlite_to_store_error)?;
    let mut names = vec![String::new()];
    let mut index = std::collections::HashMap::new();
    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        let path = text_column(row, 1)?.trim_end_matches(['/', '\\']);
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let Ok(next) = u16::try_from(names.len()) else {
            break;
        };
        index.insert(text_column(row, 0)?.to_owned(), next);
        names.push(crate::bm25::fold_token(name));
    }
    Ok((names, index))
}

/// One entry that [`NameTable::score_entries`] matched.
struct ScoredEntry {
    entry_idx: usize,
    title_mask: u64,
    dir_mask: u64,
    exact_stem: bool,
    ext_match: bool,
    score: f32,
}

// --- Copies (SPEC-0006-R72, SPEC-0010-R76) ----------------------------------

/// The first bytes of an identity, enough to compare two.
type IdentityPrefix = [u8; 16];

/// The files that have at least one other file with the same identity
/// (SPEC-0006-R71). The other files and the identities are not kept.
#[derive(Default)]
struct CopyTable {
    /// `(file id, group)`, by file ID.
    group_of: Vec<(i64, u32)>,
    /// The entries of all groups, those of one group together.
    members: Vec<u32>,
    /// The members of group `g` are `members[starts[g]..starts[g + 1]]`.
    starts: Vec<u32>,
}

impl CopyTable {
    /// From the identity of each entry that has one.
    fn new(mut identities: Vec<(IdentityPrefix, u32)>, entries: &[FoldedFileEntry]) -> Self {
        identities.sort_unstable();
        let mut table = Self::default();
        for group in identities.chunk_by(|left, right| left.0 == right.0) {
            if group.len() < 2 {
                continue;
            }
            // Both are at most the number of entries, which fits.
            let number = table.starts.len() as u32;
            table.starts.push(table.members.len() as u32);
            for &(_, entry) in group {
                table.members.push(entry);
                table
                    .group_of
                    .push((entries[entry as usize].file_id, number));
            }
        }
        table.starts.push(table.members.len() as u32);
        table.group_of.sort_unstable();
        table.group_of.shrink_to_fit();
        table.members.shrink_to_fit();
        table.starts.shrink_to_fit();
        table
    }

    fn group(&self, file: FileId) -> Option<u32> {
        let at = self
            .group_of
            .binary_search_by_key(&file.0, |&(file, _)| file)
            .ok()?;
        Some(self.group_of[at].1)
    }

    fn members(&self, group: u32) -> &[u32] {
        let group = group as usize;
        &self.members[self.starts[group] as usize..self.starts[group + 1] as usize]
    }
}

/// One file of an identity, as the table orders it.
#[derive(Clone, Copy)]
pub(crate) struct CopyMember {
    pub(crate) file: FileId,
    /// The score of the name for the query; 0 when no term matches.
    pub(crate) score: f32,
    pub(crate) modified: i64,
    entry_idx: usize,
}

/// The files of one identity that a request may return.
pub(crate) struct Copies {
    /// The asked files of this identity, in the order in which they were asked.
    pub(crate) asked: Vec<FileId>,
    /// By the score of the name, then the newest; equal ones by file ID.
    pub(crate) members: Vec<CopyMember>,
}

impl NameTable {
    /// Whether any file has a copy.
    pub(crate) fn has_copies(&self) -> bool {
        !self.copies.members.is_empty()
    }

    /// The identities of the `asked` files that have more than the asked file
    /// to choose from, with the members that are in `allowed`.
    pub(crate) fn copies_of(
        &self,
        query: &str,
        asked: &[FileId],
        allowed: Option<&FileSet>,
    ) -> Vec<Copies> {
        let mut found: Vec<Copies> = Vec::new();
        let mut at_group: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        for &file in asked {
            let Some(group) = self.copies.group(file) else {
                continue;
            };
            let at = *at_group.entry(group).or_insert_with(|| {
                let members = self
                    .copies
                    .members(group)
                    .iter()
                    .map(|&entry| {
                        let entry_idx = entry as usize;
                        let entry = &self.entries[entry_idx];
                        CopyMember {
                            file: FileId(entry.file_id),
                            score: 0.0,
                            modified: entry.modified,
                            entry_idx,
                        }
                    })
                    .filter(|member| allowed.is_none_or(|set| set.contains(member.file)))
                    .collect();
                found.push(Copies {
                    asked: Vec::new(),
                    members,
                });
                found.len() - 1
            });
            found[at].asked.push(file);
        }
        found.retain(|copies| match copies.members.as_slice() {
            [] => false,
            [only] => copies.asked != [only.file],
            _ => true,
        });
        if found.is_empty() {
            return found;
        }
        // The pass over the table, only when there is something to order.
        let scored =
            parse_scored_query(query).map_or_else(Vec::new, |p| self.score_entries(&p, allowed));
        for copies in &mut found {
            for member in &mut copies.members {
                if let Ok(at) = scored.binary_search_by_key(&member.entry_idx, |s| s.entry_idx) {
                    member.score = scored[at].score;
                }
            }
            copies.members.sort_by(|left, right| {
                right
                    .score
                    .total_cmp(&left.score)
                    .then_with(|| right.modified.cmp(&left.modified))
                    .then_with(|| left.file.cmp(&right.file))
            });
        }
        found
    }
}

/// Per-store cache holding the latest [`NameTable`], keyed by
/// SQLite `commit_seq` so older snapshots never observe newer writes.
#[derive(Clone, Default)]
pub(crate) struct NameTableCache {
    inner: std::sync::Arc<std::sync::RwLock<Option<std::sync::Arc<NameTable>>>>,
}

impl NameTableCache {
    /// The table of the state that `connection` reads. Not to be called while
    /// the connection is in use.
    pub(crate) fn table(
        &self,
        connection: &SharedConnection,
        commit_seq: u64,
    ) -> Result<std::sync::Arc<NameTable>> {
        self.get_or_load(commit_seq, || {
            connection.with(|connection| NameTable::load(connection, commit_seq))
        })
    }

    fn get_or_load(
        &self,
        commit_seq: u64,
        load: impl FnOnce() -> Result<NameTable>,
    ) -> Result<std::sync::Arc<NameTable>> {
        if let Ok(guard) = self.inner.read()
            && let Some(table) = guard.as_ref()
            && table.commit_seq == commit_seq
        {
            return Ok(std::sync::Arc::clone(table));
        }
        let built = std::sync::Arc::new(load()?);
        if let Ok(mut guard) = self.inner.write()
            && guard
                .as_ref()
                .is_none_or(|existing| existing.commit_seq < commit_seq)
        {
            *guard = Some(std::sync::Arc::clone(&built));
        }
        Ok(built)
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn is_populated(&self) -> bool {
        self.inner.read().is_ok_and(|guard| guard.is_some())
    }
}

/// Scored filename/path retrieval (`FilenameScoring::Scored`, SPEC-0006-R57).
///
/// Reads `(id, title, rel_path, ext, modified, first passage)` in one pass with
/// the existing `FileSet` pushdown and no SQL prefilter, folds with
/// `bm25::fold_into`, matches at token boundaries, computes IDF from the same
/// pass, ranks title above `rel_path` directory segments with stem and
/// extension bonuses, and breaks score ties by `modified DESC, title, id`.
#[cfg(test)]
pub(crate) fn filename_files_scored(
    conn: &Connection,
    query: &str,
    limit: usize,
    files: Option<&FileSet>,
) -> Result<Vec<NameHit>> {
    if limit == 0 || files.is_some_and(FileSet::is_empty) {
        return Ok(Vec::new());
    }
    let Some(parsed) = parse_scored_query(query) else {
        return Ok(Vec::new());
    };
    let cap = limit.clamp(1, 200);
    let inline_files = files.filter(|set| set.len() <= MAX_INLINE_FILE_BINDS);
    let post_filter = files.filter(|set| set.len() > MAX_INLINE_FILE_BINDS);

    let mut sql = String::from(FILENAME_SCORED_SCAN_SQL);
    let mut values = Vec::new();
    if !push_file_predicate(inline_files, "f.id", &mut sql, &mut values) {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let mut rows = statement
        .query(rusqlite::params_from_iter(values.iter()))
        .map_err(sqlite_to_store_error)?;

    let all_bits = if parsed.terms.len() == 64 {
        u64::MAX
    } else {
        (1_u64 << parsed.terms.len()) - 1
    };

    let mut total_docs = 0_u64;
    let mut df = [0_u64; MAX_SCORED_FILENAME_TERMS];
    let mut candidates: Vec<ScoredCandidate> = Vec::new();
    let mut title_buf = String::new();
    let mut dir_buf = String::new();

    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        let id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
        if let Some(allowed) = post_filter
            && !allowed.contains(FileId(id))
        {
            continue;
        }
        total_docs = total_docs.saturating_add(1);
        let raw_title = text_column(row, 1)?;
        let rel_path = text_column(row, 2)?;

        title_buf.clear();
        crate::bm25::fold_into(raw_title, &mut title_buf);
        let raw_ext = text_column(row, 3)?.trim().trim_start_matches('.');
        let fallback_ext = if raw_ext.is_empty() {
            let basename = rel_path
                .rsplit_once(['/', '\\'])
                .map_or(rel_path, |(_, base)| base);
            split_trailing_extension(basename).1
        } else {
            None
        };
        let file_ext = fallback_ext.as_deref().unwrap_or(raw_ext);
        let title_mask =
            match_folded_tokens(&title_buf, &parsed) | match_extension_tokens(file_ext, &parsed);

        let dir_part = rel_path.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir);
        let dir_mask = if dir_part.is_empty() {
            0
        } else {
            dir_buf.clear();
            crate::bm25::fold_into(dir_part, &mut dir_buf);
            match_folded_tokens(&dir_buf, &parsed)
        };

        let matched_any = title_mask | dir_mask;
        if matched_any == 0 {
            continue;
        }
        let mut bits = matched_any;
        while bits != 0 {
            let index = bits.trailing_zeros() as usize;
            df[index] = df[index].saturating_add(1);
            bits &= bits - 1;
        }

        let ext_match = parsed
            .ext
            .as_deref()
            .is_some_and(|qext| !file_ext.is_empty() && file_ext.eq_ignore_ascii_case(qext));

        let exact_stem = if title_mask == all_bits && !parsed.folded_stem_basename.is_empty() {
            let title_trimmed = title_buf.trim();
            let title_stem = match parsed.ext.as_deref() {
                Some(qext) => strip_folded_extension(title_trimmed, qext),
                None => strip_folded_extension(title_trimmed, file_ext),
            };
            stem_tokens_equal(title_stem, &parsed.folded_stem_basename)
        } else {
            false
        };

        let modified: i64 = row.get(4).map_err(sqlite_to_store_error)?;
        let passage_id: Option<i64> = row.get(5).map_err(sqlite_to_store_error)?;
        candidates.push(ScoredCandidate {
            file_id: id,
            passage_id,
            modified,
            title: raw_title.to_owned(),
            folders: if dir_part.is_empty() {
                String::new()
            } else {
                dir_buf.clone()
            },
            ext: file_ext.to_ascii_lowercase(),
            title_mask,
            dir_mask,
            exact_stem,
            ext_match,
            score: 0.0,
        });
    }

    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    let doc_count = total_docs as f64;
    let term_count = parsed.terms.len();
    let mut idf = [0.0_f64; MAX_SCORED_FILENAME_TERMS];
    let mut total_idf = 0.0_f64;
    for index in 0..term_count {
        let value = ((doc_count + 1.0) / (df[index] as f64 + 1.0)).ln() + 1.0;
        idf[index] = value;
        total_idf += value;
    }

    let has_query_ext = parsed.ext.is_some();
    for candidate in &mut candidates {
        candidate.score = compute_scored_filename_score(
            candidate.title_mask,
            candidate.dir_mask,
            candidate.exact_stem,
            candidate.ext_match,
            &idf[..term_count],
            total_idf,
            has_query_ext,
        );
    }

    let order = |left: &ScoredCandidate, right: &ScoredCandidate| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| right.modified.cmp(&left.modified))
            .then_with(|| left.title.cmp(&right.title))
            .then_with(|| left.file_id.cmp(&right.file_id))
    };
    if candidates.len() > cap {
        candidates.select_nth_unstable_by(cap - 1, order);
        candidates.truncate(cap);
    }
    candidates.sort_unstable_by(order);

    let words = NameWords::of(query);
    Ok(candidates
        .into_iter()
        .map(|candidate| {
            let file = FileId(candidate.file_id);
            let mut title = String::new();
            crate::bm25::fold_into(&candidate.title, &mut title);
            NameHit {
                file,
                unit: name_unit(file, candidate.passage_id),
                score: candidate.score,
                every_word: words.all_held_by(&title, &candidate.ext, &candidate.folders),
            }
        })
        .collect())
}

/// A text column as `&str`; a NULL or non-text value reads as empty.
fn text_column<'row>(row: &'row rusqlite::Row<'_>, index: usize) -> Result<&'row str> {
    let value = row.get_ref(index).map_err(sqlite_to_store_error)?;
    Ok(match value {
        rusqlite::types::ValueRef::Text(bytes) => std::str::from_utf8(bytes).unwrap_or(""),
        _ => "",
    })
}

/// The filename terms of a query, folded like the names they match.
fn folded_filename_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for term in filename_terms(query) {
        let mut folded = String::with_capacity(term.len());
        crate::bm25::fold_into(&term, &mut folded);
        if folded.chars().count() >= 2 && !terms.contains(&folded) {
            terms.push(folded);
        }
    }
    terms
}

/// The lowercase, deduplicated, at-least-two-character terms of a query.
///
/// The query is NFC-normalized before lowercasing so an NFD name and its NFC
/// form produce the same bytes (SPEC-0006-R45).
pub(crate) fn filename_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let normalized: String = query.nfc().collect();
    for token in normalized.split(|character: char| !character.is_alphanumeric()) {
        let term = token.trim().to_lowercase();
        if term.chars().count() >= 2 && !terms.contains(&term) {
            terms.push(term);
        }
    }
    terms
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use proptest::prelude::*;
    use rusqlite::Connection;
    use seeky_core::{CopyGroup, FileId, FileSet, PassageId, UnitRef};

    #[test]
    fn instant_stage_queries_avoid_full_table_scans() {
        // SPEC-0007-R49/S2 hardening: the filename scan reaches ordinal-0
        // passages through the partial index instead of scanning every
        // passage. Checked against the SQL `filename_files` runs.
        let mut connection = Connection::open_in_memory().expect("in-memory sqlite");
        crate::schema::create_latest_schema(&mut connection, &crate::BackendDefaults::default())
            .expect("schema");
        let plan_of = |sql: &str| {
            connection
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .expect("explain")
                .query_map([], |row| row.get::<_, String>(3))
                .expect("plan rows")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("plan")
                .join(" | ")
        };
        let plan = plan_of(super::FILENAME_SCAN_SQL);
        // SQLite names tables by their alias (`SCAN p`), so check each step:
        // the passage scan must go through the partial index, and each file is
        // a primary-key lookup.
        for step in plan.split(" | ") {
            if step.starts_with("SCAN p") || step.starts_with("SCAN passages") {
                assert!(
                    step.contains("idx_passages_ordinal_zero"),
                    "filename scan must read passages through the ordinal-0 index, got: {plan}"
                );
            }
            assert!(
                !(step.starts_with("SCAN f") && !step.contains("INDEX")),
                "filename scan must not scan files without an index, got: {plan}"
            );
        }
        assert!(
            plan.contains("idx_passages_ordinal_zero"),
            "filename scan must use the ordinal-0 index, got: {plan}"
        );
        // The table of names reads every row of `files`, also a file without a
        // passage (SPEC-0006-R72), and seeks the first passage of each.
        let plan = plan_of(super::FILENAME_SCORED_SCAN_SQL);
        assert!(
            plan.contains("SEARCH p USING COVERING INDEX idx_passages_ordinal_zero"),
            "the first passage of a file is a seek in the ordinal-0 index, got: {plan}"
        );
    }

    /// Microbenchmark (SPEC-0006-R45, S1): the Rust-folded filename scan against
    /// the as-built `instr(lower(...))` SQL over 100k synthetic files.
    ///
    /// ```text
    /// cargo test -p seeky-store --release --lib -- --ignored filename_fold_scan_latency --nocapture
    /// ```
    #[test]
    #[ignore = "microbenchmark; run explicitly with --ignored --release"]
    #[allow(clippy::print_stdout)]
    fn filename_fold_scan_latency() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE files (id INTEGER PRIMARY KEY, title TEXT NOT NULL,
                                     path TEXT NOT NULL, modified INTEGER NOT NULL);
                 CREATE TABLE passages (id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL,
                                        ordinal INTEGER NOT NULL);",
            )
            .unwrap();
        let words = [
            "Relatório",
            "PRESTAÇÃO",
            "contas",
            "Acordo",
            "Fornecimento",
            "manutenção",
            "predial",
            "cópia",
            "idêntica",
            "invoice",
            "budget",
            "annual",
            "Contrato",
            "notas",
            "reunião",
            "Edital",
            "licitação",
            "projeto",
            "final",
            "draft",
        ];
        let extensions = ["pdf", "docx", "txt", "xlsx", "md"];
        let files = 100_000_i64;
        {
            let transaction = connection.unchecked_transaction().unwrap();
            let mut file = transaction
                .prepare("INSERT INTO files VALUES (?1, ?2, ?3, ?4)")
                .unwrap();
            let mut passage = transaction
                .prepare("INSERT INTO passages VALUES (?1, ?1, 0)")
                .unwrap();
            for id in 0..files {
                let index = usize::try_from(id).unwrap();
                let title = format!(
                    "{} {} {} {}",
                    words[index % words.len()],
                    words[(index / 7) % words.len()],
                    words[(index / 49) % words.len()],
                    id
                );
                let path = format!(
                    "C:/Users/someone/Documents/{}/{}/{title}.{}",
                    words[(index / 3) % words.len()],
                    index % 97,
                    extensions[index % extensions.len()]
                );
                file.execute(rusqlite::params![id, title, path, id % 5_000])
                    .unwrap();
                passage.execute(rusqlite::params![id]).unwrap();
            }
            drop(file);
            drop(passage);
            transaction.commit().unwrap();
        }
        let queries = [
            "relatório anual",
            "prestação de contas",
            "Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
            "invoice 4711",
            "zzqx nonexistent",
            "contrato final",
        ];
        let as_built = |query: &str| -> Vec<i64> {
            let terms = super::filename_terms(query);
            let mut sql = String::from(
                "SELECT f.id FROM passages p JOIN files f ON f.id = p.file_id
                 WHERE p.ordinal = 0 AND (",
            );
            let mut values = Vec::new();
            for (index, term) in terms.iter().enumerate() {
                if index > 0 {
                    sql.push_str(" OR ");
                }
                sql.push_str("instr(lower(f.title), ?) > 0 OR instr(lower(f.path), ?) > 0");
                values.push(term.clone());
                values.push(term.clone());
            }
            sql.push_str(") ORDER BY f.modified DESC, f.title, p.id LIMIT 40");
            let mut statement = connection.prepare(&sql).unwrap();
            statement
                .query_map(rusqlite::params_from_iter(values.iter()), |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<i64>>>()
                .unwrap()
        };
        let percentile = |samples: &mut Vec<f64>, q: f64| -> f64 {
            samples.sort_by(f64::total_cmp);
            let rank = ((samples.len() as f64 - 1.0) * q).round() as usize;
            samples[rank]
        };
        for (label, folded) in [("as-built instr(lower())", false), ("rust fold", true)] {
            let mut samples = Vec::new();
            for _ in 0..10 {
                for query in queries {
                    let started = std::time::Instant::now();
                    let hits = if folded {
                        super::filename_files(&connection, query, 40, None)
                            .unwrap()
                            .into_iter()
                            .map(|(file, _)| file.0)
                            .collect()
                    } else {
                        as_built(query)
                    };
                    samples.push(started.elapsed().as_secs_f64() * 1_000.0);
                    std::hint::black_box(hits);
                }
            }
            let p50 = percentile(&mut samples, 0.50);
            let p95 = percentile(&mut samples, 0.95);
            println!("{label}: {files} files, p50 {p50:.2} ms, p95 {p95:.2} ms");
        }
    }

    /// Microbenchmark (SPEC-0006-R72, S1): the build of the table of names over
    /// the real schema. Every fifth file has no passage.
    ///
    /// ```text
    /// cargo test -p seeky-store --release --lib -- --ignored name_table_build_latency --nocapture
    /// ```
    #[test]
    #[ignore = "microbenchmark; run explicitly with --ignored --release"]
    #[allow(clippy::print_stdout)]
    fn name_table_build_latency() {
        for files in [50_000_i64, 100_000] {
            let directory = tempfile::tempdir().unwrap();
            let mut connection = Connection::open(directory.path().join("names.db")).unwrap();
            crate::schema::create_latest_schema(
                &mut connection,
                &crate::BackendDefaults::default(),
            )
            .unwrap();
            let transaction = connection.unchecked_transaction().unwrap();
            transaction
                .execute_batch(
                    "INSERT INTO roots (id, path, created_at, watch_enabled)
                     VALUES ('r1', 'C:/docs', 0, 1);",
                )
                .unwrap();
            {
                let mut file = transaction
                    .prepare(
                        "INSERT INTO files (id, doc_id, root_id, rel_path, path, title, ext,
                                            size, modified, indexed_at)
                         VALUES (?1, ?2, 'r1', ?3, ?3, ?4, 'pdf', 1, ?5, 0)",
                    )
                    .unwrap();
                let mut passage = transaction
                    .prepare(
                        "INSERT INTO passages (file_id, chunking_id, ordinal, text_zstd,
                                               start_offset, end_offset)
                         VALUES (?1, 1, ?2, zeroblob(400), 0, 1)",
                    )
                    .unwrap();
                for id in 1..=files {
                    let title = format!("Relatório anual de prestação de contas {id}");
                    let rel_path = format!("pasta-{}/{}/{title}.pdf", id % 97, id % 13);
                    file.execute(rusqlite::params![
                        id,
                        format!("doc-{id}"),
                        rel_path,
                        title,
                        id % 5_000
                    ])
                    .unwrap();
                    if id % 5 != 0 {
                        for ordinal in 0..4 {
                            passage.execute([id, ordinal]).unwrap();
                        }
                    }
                }
            }
            transaction.commit().unwrap();
            let mut samples: Vec<f64> = (0..15)
                .map(|_| {
                    let started = std::time::Instant::now();
                    let table = super::NameTable::load(&connection, 1).unwrap();
                    let elapsed = started.elapsed().as_secs_f64() * 1_000.0;
                    std::hint::black_box(table.entries.len());
                    elapsed
                })
                .collect();
            samples.sort_by(f64::total_cmp);
            let entries = super::NameTable::load(&connection, 1)
                .unwrap()
                .entries
                .len();
            println!(
                "{files} files: {entries} entries, p50 {:.1} ms, max {:.1} ms",
                samples[samples.len() / 2],
                samples[samples.len() - 1]
            );
        }
    }

    fn seed_scored_db(rows: &[(i64, &str, &str, &str, &str, i64)]) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE files (
                     id INTEGER PRIMARY KEY,
                     title TEXT NOT NULL,
                     rel_path TEXT NOT NULL,
                     path TEXT NOT NULL,
                     ext TEXT NOT NULL,
                     modified INTEGER NOT NULL,
                     root_id TEXT NOT NULL DEFAULT '',
                     content_hash BLOB
                 );
                 CREATE TABLE roots (id TEXT PRIMARY KEY, path TEXT NOT NULL);
                 CREATE TABLE passages (
                     id INTEGER PRIMARY KEY,
                     file_id INTEGER NOT NULL,
                     ordinal INTEGER NOT NULL
                 );",
            )
            .unwrap();
        for &(id, title, rel_path, path, ext, modified) in rows {
            connection
                .execute(
                    "INSERT INTO files (id, title, rel_path, path, ext, modified)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![id, title, rel_path, path, ext, modified],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO passages (id, file_id, ordinal) VALUES (?1, ?1, 0)",
                    rusqlite::params![id],
                )
                .unwrap();
        }
        connection
    }

    /// A table of names over registered folders. A file is its ID, the index
    /// of its root, and its path below that root.
    fn table_below(roots: &[&str], files: &[(i64, usize, &str)]) -> super::NameTable {
        let connection = seed_scored_db(&[]);
        for (index, path) in roots.iter().enumerate() {
            connection
                .execute(
                    "INSERT INTO roots (id, path) VALUES (?1, ?2)",
                    rusqlite::params![index.to_string(), path],
                )
                .unwrap();
        }
        for &(id, root, rel_path) in files {
            let name = rel_path.rsplit('/').next().unwrap();
            let (title, ext) = name.rsplit_once('.').unwrap_or((name, ""));
            connection
                .execute(
                    "INSERT INTO files (id, title, rel_path, path, ext, modified, root_id)
                     VALUES (?1, ?2, ?3, ?3 || ?1, ?4, 0, ?5)",
                    rusqlite::params![id, title, rel_path, ext, root.to_string()],
                )
                .unwrap();
        }
        super::NameTable::load(&connection, 1).unwrap()
    }

    /// The files below the folders that `in:` names with `/`.
    fn files_in(table: &super::NameTable, typed: &str) -> Vec<i64> {
        let chain: Vec<String> = typed.split('/').map(crate::bm25::fold_token).collect();
        let files = table.files_below(std::slice::from_ref(&chain));
        assert_eq!(table.has_folder(&chain), !files.is_empty(), "{typed}");
        files.ids().iter().map(|file| file.0).collect()
    }

    #[test]
    fn in_takes_the_name_of_a_folder_under_any_root() {
        // SPEC-0010-R74: every folder with the name, at any depth, as a whole
        // path component.
        let table = table_below(
            &["C:/work/alpha", "D:/beta"],
            &[
                (1, 0, "reports/q1.txt"),
                (2, 0, "x/y/reports/deep/q2.txt"),
                (3, 1, "reports/q3.txt"),
                (4, 0, "report/q4.txt"),
                (5, 1, "my reports/q5.txt"),
                (6, 0, "reports.txt"),
                (7, 1, "a/b/c/d.txt"),
                (8, 1, "a/c/e.txt"),
            ],
        );
        for (typed, expected) in [
            ("reports", &[1, 2, 3][..]),
            ("report", &[4]),
            ("reports/deep", &[2]),
            ("a/b/c", &[7]),
            ("b/c", &[7]),
            ("a/c", &[8]),
            ("c", &[7, 8]),
            ("c/a", &[]),
            ("d.txt", &[]),
        ] {
            assert_eq!(files_in(&table, typed), expected, "{typed}");
        }
        // Every chain has to hold.
        let chains = [vec!["reports".to_string()], vec!["deep".to_string()]];
        assert_eq!(table.files_below(&chains).ids(), [seeky_core::FileId(2)]);
    }

    #[test]
    fn in_ignores_case_and_accents() {
        // SPEC-0010-R74: the fold of SPEC-0006-R45, also of a decomposed name.
        let table = table_below(
            &["C:/Relat\u{f3}rios"],
            &[
                (1, 0, "Presta\u{e7}\u{e3}o/\u{c1}REA/a.txt"),
                (2, 0, "Reunia\u{303}o/b.txt"),
            ],
        );
        for typed in [
            "prestacao",
            "PRESTA\u{c7}\u{c3}O/area",
            "relatorios/Presta\u{e7}\u{e3}o",
        ] {
            assert_eq!(files_in(&table, typed), [1], "{typed}");
        }
        assert_eq!(files_in(&table, "reuni\u{e3}o"), [2]);
    }

    #[test]
    fn in_with_the_name_of_a_registered_folder() {
        // SPEC-0010-R74: the last component of the path of a root is a folder
        // too. What lies above a root is not.
        let table = table_below(
            &[r"C:\docs\Projects", "D:/archive/"],
            &[
                (1, 0, "top.txt"),
                (2, 0, "sub/a.txt"),
                (3, 1, "b.txt"),
                (4, 1, "Projects/c.txt"),
            ],
        );
        for (typed, expected) in [
            ("projects", &[1, 2, 4][..]),
            ("projects/sub", &[2]),
            ("archive", &[3, 4]),
            ("archive/projects", &[4]),
            ("docs", &[]),
            ("docs/projects", &[]),
        ] {
            assert_eq!(files_in(&table, typed), expected, "{typed}");
        }
    }

    /// The files that have the words, one behind the other, in a name.
    fn files_named(table: &super::NameTable, words: &str) -> Vec<i64> {
        let words: Vec<String> = words.split_whitespace().map(str::to_owned).collect();
        table
            .files_with(&words)
            .ids()
            .iter()
            .map(|file| file.0)
            .collect()
    }

    #[test]
    fn a_word_or_a_phrase_stands_in_one_name() {
        // SPEC-0006-R72, SPEC-0010-R75: in the file name, whose extension is a
        // part of it, or in the name of one folder below the root.
        let table = table_below(
            &["C:/corpus/root words"],
            &[
                (1, 0, "Reports/annual report.pdf"),
                (2, 0, "x/annual/report.txt"),
                (3, 0, "report_annual.txt"),
                (4, 0, "Or\u{e7}amento 2024.DOCX"),
                (5, 0, "a/b c/d.md"),
                (6, 0, "readme"),
                (7, 0, "Stra\u{df}e/e.\u{e9}t\u{e9}"),
            ],
        );
        for (words, expected) in [
            // Whole words only, without regard to case and accents.
            ("report", &[1, 2, 3][..]),
            ("reports", &[1]),
            ("repor", &[]),
            ("annual", &[1, 2, 3]),
            ("orcamento", &[4]),
            ("docx", &[4]),
            ("readme", &[6]),
            ("ete", &[7]),
            // A phrase stands in one name.
            ("annual report", &[1]),
            ("report pdf", &[1]),
            ("report annual", &[3]),
            ("b c", &[5]),
            ("a b", &[]),
            ("c d", &[]),
            // The path of the root never counts, nor its last component.
            ("corpus", &[]),
            ("root", &[]),
            ("", &[]),
        ] {
            assert_eq!(files_named(&table, words), expected, "{words:?}");
        }
    }

    /// What the table and the direct scan say of each file that they return:
    /// the files whose name holds every word.
    fn files_with_every_word(conn: &Connection, table: &super::NameTable, query: &str) -> Vec<i64> {
        let hits = table.search(query, 10, None);
        assert_eq!(
            hits,
            super::filename_files_scored(conn, query, 10, None).unwrap(),
            "table and direct scan differ for {query:?}"
        );
        let mut files: Vec<i64> = hits
            .iter()
            .filter(|hit| hit.every_word)
            .map(|hit| hit.file.0)
            .collect();
        files.sort_unstable();
        files
    }

    #[test]
    fn a_name_says_whether_it_holds_every_word() {
        // SPEC-0006-R72
        let row = |id, title, rel_path, ext| (id, title, rel_path, rel_path, ext, 100_i64);
        let conn = seed_scored_db(&[
            row(
                1,
                "Relatório anual",
                "finanças/2024/Relatório anual.pdf",
                "pdf",
            ),
            row(2, "vitamina c", "saude/vitamina c.txt", "txt"),
            row(3, "vitamina d", "saude/vitamina d.txt", "txt"),
            row(
                4,
                "carta de apresentação",
                "carta de apresentação.txt",
                "txt",
            ),
            row(5, "notas", "relatorio/anual/notas.txt", "txt"),
        ]);
        let table = super::NameTable::load(&conn, 1).unwrap();
        let held = |query: &str| files_with_every_word(&conn, &table, query);

        // The title alone; with folders; with the extension as a word.
        assert_eq!(held("relatorio anual"), [1]);
        assert_eq!(held("RELATÓRIO financas 2024"), [1]);
        assert_eq!(held("relatorio pdf"), [1]);
        // The match rules of R57: a prefix for a word, a whole token else.
        assert_eq!(held("relat anu"), [1]);
        assert!(held("relatorio 202").is_empty());
        // One word of the query is nowhere.
        assert!(held("relatorio orcamento").is_empty());
        // The folders alone, or the extension alone, do not make a name.
        assert!(held("financas 2024").is_empty());
        assert!(held("pdf").is_empty());
        // A query that ends in an extension needs it.
        assert_eq!(held("relatorio anual.pdf"), [1]);
        assert!(held("relatorio anual.docx").is_empty());
        // Function words do not count, unless the query has no other word.
        assert_eq!(held("o relatorio da anual"), [1]);
        assert_eq!(held("de"), [4]);
        // A token of one character that the score drops counts.
        assert_eq!(held("vitamina c"), [2]);
        assert_eq!(held("vitamina"), [2, 3]);
    }

    #[test]
    fn the_folder_alone_does_not_make_a_name_count_twice() {
        // SPEC-0010-R71: forty pictures of one folder whose name holds the
        // words must not stand before the documents.
        let row = |id, title, rel_path| (id, title, rel_path, rel_path, "png", 100_i64);
        let conn = seed_scored_db(&[
            row(1, "img 0001", "ferias na praia/img 0001.png"),
            row(2, "img 0002", "ferias na praia/img 0002.png"),
            row(3, "praia", "ferias na praia/praia.png"),
        ]);
        let table = super::NameTable::load(&conn, 1).unwrap();
        assert_eq!(table.search("ferias praia", 10, None).len(), 3);
        assert_eq!(files_with_every_word(&conn, &table, "ferias praia"), [3]);
    }

    #[test]
    fn filename_scorer_ranks_higher_term_coverage_above_newer_partial_match() {
        // SPEC-0006-R57: higher IDF-weighted term coverage beats recency.
        let conn = seed_scored_db(&[
            (
                1,
                "relatorio manutencao predial",
                "contratos/relatorio manutencao predial.pdf",
                "C:/Users/alice/Documents/contratos/relatorio manutencao predial.pdf",
                "pdf",
                100,
            ),
            (
                2,
                "relatorio",
                "outros/relatorio.pdf",
                "C:/Users/alice/Documents/outros/relatorio.pdf",
                "pdf",
                900,
            ),
            (
                3,
                "notas diversas",
                "relatorio/manutencao/notas diversas.txt",
                "C:/Users/alice/Documents/relatorio/manutencao/notas diversas.txt",
                "txt",
                950,
            ),
        ]);
        let hits =
            super::filename_files_scored(&conn, "relatorio manutencao predial", 10, None).unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(
            hits[0].file.0, 1,
            "full title match must outrank newer partial match"
        );
        for score in hits.iter().map(|hit| hit.score) {
            assert!(score.is_finite() && score > 0.0 && score <= 1.0);
        }
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn filename_scorer_numeric_terms_match_whole_tokens_only() {
        // SPEC-0006-R57: numeric term `31` must not match `131`, `231`, or `310`.
        let conn = seed_scored_db(&[
            (1, "copia 31", "copia 31.pdf", "/r/copia 31.pdf", "pdf", 100),
            (
                2,
                "copia 131",
                "copia 131.pdf",
                "/r/copia 131.pdf",
                "pdf",
                200,
            ),
            (
                3,
                "copia 231",
                "copia 231.pdf",
                "/r/copia 231.pdf",
                "pdf",
                300,
            ),
            (
                4,
                "copia 310",
                "copia 310.pdf",
                "/r/copia 310.pdf",
                "pdf",
                400,
            ),
        ]);
        let hits = super::filename_files_scored(&conn, "31", 10, None).unwrap();
        let ids: Vec<i64> = hits.into_iter().map(|hit| hit.file.0).collect();
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn filename_scorer_keeps_single_digit_terms_as_whole_tokens() {
        // SPEC-0006-R57 (v0.16, ADR-0086): a one-character numeric query term
        // is kept and matches only an equal whole token, so `helper 2` ranks
        // above newer numbered siblings instead of tying with them.
        let conn = seed_scored_db(&[
            (
                1,
                "Extraction pipeline helper 2",
                "go/Extraction pipeline helper 2.go",
                "/r/go/1.go",
                "go",
                100,
            ),
            (
                2,
                "Extraction pipeline helper 7",
                "go/Extraction pipeline helper 7.go",
                "/r/go/2.go",
                "go",
                700,
            ),
            (
                3,
                "Extraction pipeline helper 12",
                "go/Extraction pipeline helper 12.go",
                "/r/go/3.go",
                "go",
                900,
            ),
            (
                4,
                "Extraction pipeline helper 20",
                "go/Extraction pipeline helper 20.go",
                "/r/go/4.go",
                "go",
                800,
            ),
        ]);
        let hits = super::filename_files_scored(
            &conn,
            "go package main func extraction_pipeline_helper_2_002Sum",
            10,
            None,
        )
        .unwrap();
        assert_eq!(hits.first().map(|hit| hit.file.0), Some(1));
        assert!(
            hits[0].score > hits[1].score,
            "the digit must break the tie"
        );

        // The digit alone matches only the equal whole token: not `12`, not `20`.
        let digit_only = super::filename_files_scored(&conn, "2", 10, None).unwrap();
        let ids: Vec<i64> = digit_only.into_iter().map(|hit| hit.file.0).collect();
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn filename_scorer_still_drops_single_letter_terms() {
        // SPEC-0006-R57 (v0.16, ADR-0086): one-character non-digit terms stay
        // dropped, so pt function words add no term and match nothing.
        let conn = seed_scored_db(&[
            (1, "a e o", "a e o.txt", "/r/1.txt", "txt", 100),
            (2, "relatorio", "relatorio.txt", "/r/2.txt", "txt", 200),
        ]);
        for query in ["a", "e", "o", "a e o"] {
            assert!(
                super::filename_files_scored(&conn, query, 10, None)
                    .unwrap()
                    .is_empty(),
                "{query:?} must add no term"
            );
        }
        let hits = super::filename_files_scored(&conn, "o relatorio", 10, None).unwrap();
        let ids: Vec<i64> = hits.into_iter().map(|hit| hit.file.0).collect();
        assert_eq!(ids, vec![2]);
    }

    #[test]
    fn filename_scorer_ignores_root_and_user_path_components() {
        // SPEC-0006-R57: absolute path components outside `rel_path` never match.
        let conn = seed_scored_db(&[(
            1,
            "quarterly budget",
            "finance/2026/quarterly budget.xlsx",
            "C:/Users/alice/Documents/SecretRoot/finance/2026/quarterly budget.xlsx",
            "xlsx",
            500,
        )]);
        for forbidden in ["users", "alice", "documents", "secretroot"] {
            let hits = super::filename_files_scored(&conn, forbidden, 10, None).unwrap();
            assert!(
                hits.is_empty(),
                "root/user component {forbidden:?} must not match"
            );
        }
        let dir_hits = super::filename_files_scored(&conn, "finance", 10, None).unwrap();
        assert_eq!(dir_hits.len(), 1);
        assert_eq!(dir_hits[0].file.0, 1);
    }

    #[test]
    fn filename_scorer_folds_latin_diacritics_and_handles_punctuation() {
        // SPEC-0006-R57: R45 fold, punctuation (`—`, `()`), stem & extension bonuses.
        let conn = seed_scored_db(&[
            (
                1,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 31)",
                "contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
                "/r/contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
                "pdf",
                100,
            ),
            (
                2,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 31)",
                "contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).docx",
                "/r/contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).docx",
                "docx",
                900,
            ),
            (
                3,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 131)",
                "contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 131).pdf",
                "/r/contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 131).pdf",
                "pdf",
                950,
            ),
        ]);
        for query in [
            "Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
            "ACORDO DE FORNECIMENTO MANUTENCAO PREDIAL COPIA IDENTICA 31.PDF",
        ] {
            let hits = super::filename_files_scored(&conn, query, 10, None).unwrap();
            assert_eq!(hits.len(), 3, "query {query:?}");
            assert_eq!(
                hits[0].file.0, 1,
                "exact stem + .pdf must rank first for {query:?}"
            );
            assert_eq!(
                hits[1].file.0, 2,
                "exact stem + wrong ext ranks second for {query:?}"
            );
            assert_eq!(
                hits[2].file.0, 3,
                "131 missing 31 ranks third for {query:?}"
            );
        }
    }

    #[test]
    fn filename_scorer_preserves_as_built_tiebreak_for_equal_scores() {
        // SPEC-0006-R57: equal scores break by `modified DESC, title ASC, p.id ASC`.
        let conn = seed_scored_db(&[
            (1, "report beta", "report beta.txt", "/r/1.txt", "txt", 100),
            (
                2,
                "report gamma",
                "report gamma.txt",
                "/r/2.txt",
                "txt",
                200,
            ),
            (
                3,
                "report alpha",
                "report alpha.txt",
                "/r/3.txt",
                "txt",
                200,
            ),
            (
                4,
                "report alpha",
                "report alpha.txt",
                "/r/4.txt",
                "txt",
                200,
            ),
        ]);
        let hits = super::filename_files_scored(&conn, "report", 10, None).unwrap();
        let ids: Vec<i64> = hits.iter().map(|hit| hit.file.0).collect();
        assert_eq!(ids, vec![3, 4, 2, 1]);
        for pair in hits.windows(2) {
            assert_eq!(pair[0].score, pair[1].score);
        }
    }

    #[test]
    fn filename_scorer_keeps_non_latin_names_unfolded() {
        // SPEC-0006-R57 / P5: non-Latin scripts keep their characters unfolded
        // (no Latin diacritic stripping or corruption).
        let conn = seed_scored_db(&[
            (
                1,
                "契約書 2026",
                "docs/契約書 2026.pdf",
                "/r/1.pdf",
                "pdf",
                100,
            ),
            (
                2,
                "документ отчёт",
                "docs/документ отчёт.txt",
                "/r/2.txt",
                "txt",
                200,
            ),
            (
                3,
                "αριθμός αναφορά",
                "docs/αριθμός αναφορά.pdf",
                "/r/3.pdf",
                "pdf",
                300,
            ),
            (
                4,
                "تقرير سنوي",
                "docs/تقرير سنوي.pdf",
                "/r/4.pdf",
                "pdf",
                400,
            ),
        ]);
        assert_eq!(
            super::filename_files_scored(&conn, "契約書", 10, None).unwrap()[0]
                .file
                .0,
            1
        );
        assert_eq!(
            super::filename_files_scored(&conn, "ДОКУМЕНТ", 10, None).unwrap()[0]
                .file
                .0,
            2
        );
        // Greek tonos stays unfolded: `αριθμός` matches `αριθμός` and does not
        // spuriously fold to `αριθμος`.
        assert_eq!(
            super::filename_files_scored(&conn, "αριθμός", 10, None).unwrap()[0]
                .file
                .0,
            3
        );
        assert!(
            super::filename_files_scored(&conn, "αριθμος", 10, None)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            super::filename_files_scored(&conn, "تقرير", 10, None).unwrap()[0]
                .file
                .0,
            4
        );
    }

    proptest! {
        #[test]
        fn filename_scorer_monotonic_in_matched_idf_mass(
            idfs in proptest::collection::vec(1.0_f64..20.0_f64, 2..=12),
            base_mask_raw in 1_u64..4096_u64,
            extra_bit in 0_usize..12_usize,
            dir_mask_raw in 0_u64..4096_u64,
            exact_stem in proptest::bool::ANY,
            ext_match in proptest::bool::ANY,
            has_query_ext in proptest::bool::ANY,
        ) {
            // SPEC-0006-R57: adding matched IDF mass never lowers the score,
            // and every emitted score is finite and in (0, 1].
            let k = idfs.len();
            let valid_bits = (1_u64 << k) - 1;
            let mask_a = (base_mask_raw & valid_bits).max(1);
            let add_bit = 1_u64 << (extra_bit % k);
            let mask_b = mask_a | add_bit;
            let dir_mask = dir_mask_raw & valid_bits;
            let total_idf: f64 = idfs.iter().sum();

            let score_a = super::compute_scored_filename_score(
                mask_a,
                dir_mask,
                exact_stem,
                ext_match && has_query_ext,
                &idfs,
                total_idf,
                has_query_ext,
            );
            let score_b = super::compute_scored_filename_score(
                mask_b,
                dir_mask,
                exact_stem,
                ext_match && has_query_ext,
                &idfs,
                total_idf,
                has_query_ext,
            );

            prop_assert!(score_a.is_finite() && score_a > 0.0 && score_a <= 1.0);
            prop_assert!(score_b.is_finite() && score_b > 0.0 && score_b <= 1.0);
            prop_assert!(score_b >= score_a);
            if mask_b != mask_a {
                prop_assert!(score_b > score_a);
            }
        }
    }

    #[test]
    fn filename_scorer_handles_hostile_and_empty_queries_without_panic() {
        // SPEC-0006-R57: empty, punctuation-only, single-char, combining-mark,
        // NUL-bearing, and oversized queries never panic and return finite scores.
        let conn = seed_scored_db(&[
            (
                1,
                "report 2026",
                "docs/report 2026.pdf",
                "/r/1.pdf",
                "pdf",
                100,
            ),
            (2, "a", "a.pdf", "/r/2.pdf", "pdf", 200),
        ]);
        let huge = (0..300)
            .map(|i| format!("term{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let hostile = [
            "",
            "   \t\n  ",
            "—()[]{}.,;:/\\|!@#$%^&*+=?",
            "a b c 1 2 3",
            ".pdf",
            "..",
            "...",
            "\0\0\0",
            "\u{0301}\u{0302}\u{0308}",
            "🔥📄🚀",
            "a.pdf",
            "report\0 2026.pdf",
            huge.as_str(),
        ];
        for query in hostile {
            let hits = super::filename_files_scored(&conn, query, 40, None).unwrap();
            for score in hits.iter().map(|hit| hit.score) {
                assert!(score.is_finite() && score > 0.0 && score <= 1.0);
            }
        }
        assert!(
            super::filename_files_scored(&conn, "report", 0, None)
                .unwrap()
                .is_empty()
        );
    }

    // --- Copies (SPEC-0006-R72, SPEC-0010-R76) ------------------------------

    /// One file for the tests of the copies. Its passages have the ordinals
    /// `0..pages.len()` and a hash made of the page number.
    struct CopyFile<'a> {
        root: &'a str,
        rel_path: &'a str,
        title: &'a str,
        modified: i64,
        identity: Option<u8>,
        pages: &'a [u8],
    }

    fn copy_file(rel_path: &str, modified: i64, identity: Option<u8>) -> CopyFile<'_> {
        CopyFile {
            root: "r1",
            rel_path,
            title: "report",
            modified,
            identity,
            pages: &[1, 2],
        }
    }

    /// The latest schema with one row for each file; the ID of a file is its
    /// place in the list, from 1, and its passages have the IDs `10 * id + ordinal`.
    fn copies_db(files: &[CopyFile<'_>]) -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        crate::schema::create_latest_schema(&mut connection, &crate::BackendDefaults::default())
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO roots (id, path, created_at, watch_enabled)
                 VALUES ('r1', 'C:/one', 0, 1), ('r2', 'C:/two', 0, 1);",
            )
            .unwrap();
        for (id, file) in (1_i64..).zip(files) {
            connection
                .execute(
                    "INSERT INTO files (id, doc_id, root_id, rel_path, path, title, ext,
                                        size, modified, indexed_at, content_hash)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pdf', 1, ?7, 0, ?8)",
                    rusqlite::params![
                        id,
                        format!("doc-{:03}", 100 - id),
                        file.root,
                        file.rel_path,
                        format!("C:/{}/{}", file.root, file.rel_path),
                        file.title,
                        file.modified,
                        file.identity.map(|identity| match identity {
                            0 => blake3::hash(b"").as_bytes().to_vec(),
                            other => vec![other; 32],
                        }),
                    ],
                )
                .unwrap();
            for (ordinal, page) in (0_i64..).zip(file.pages) {
                connection
                    .execute(
                        "INSERT INTO passages (id, file_id, chunking_id, ordinal, text_zstd,
                                               start_offset, end_offset, text_hash)
                         VALUES (?1, ?2, 1, ?3, zeroblob(4), 0, 1, ?4)",
                        rusqlite::params![10 * id + ordinal, id, ordinal, vec![*page; 32]],
                    )
                    .unwrap();
            }
        }
        connection
    }

    fn passage(id: i64) -> UnitRef {
        UnitRef::Passage(PassageId(id))
    }

    fn ask(
        conn: &Connection,
        query: &str,
        units: &[UnitRef],
        allowed: Option<&[i64]>,
    ) -> Vec<CopyGroup> {
        let table = super::NameTable::load(conn, 1).unwrap();
        let allowed = allowed.map(|ids| FileSet::new(ids.iter().map(|&id| FileId(id)).collect()));
        crate::db::copy_groups(conn, &table, query, units, allowed.as_ref()).unwrap()
    }

    fn files(ids: &[i64]) -> Vec<FileId> {
        ids.iter().map(|&id| FileId(id)).collect()
    }

    #[test]
    fn the_table_of_names_answers_for_words_folders_and_copies() {
        // SPEC-0006-R72, SPEC-0010-R76: which files have one identity, and in
        // which order (name, date, path, ID).
        let named = CopyFile {
            title: "final report",
            ..copy_file("final report.pdf", 50, Some(7))
        };
        let other_root = CopyFile {
            root: "r2",
            ..copy_file("b/report.pdf", 200, Some(7))
        };
        let conn = copies_db(&[
            copy_file("a/report.pdf", 100, Some(7)),   // 1
            copy_file("b/report.pdf", 200, Some(7)),   // 2
            copy_file("x/y/report.pdf", 200, Some(7)), // 3
            named,                                     // 4
            other_root,                                // 5
            copy_file("alone.pdf", 1, Some(8)),        // 6
            copy_file("scan-1.pdf", 1, None),          // 7
            copy_file("scan-2.pdf", 1, None),          // 8
            copy_file("empty-1.pdf", 1, Some(0)),      // 9
            copy_file("empty-2.pdf", 1, Some(0)),      // 10
        ]);

        // Only files with another file of the same identity are in the table.
        let table = super::NameTable::load(&conn, 1).unwrap();
        assert!(table.has_copies());
        let every: Vec<FileId> = (1..=10).map(FileId).collect();
        let kept: Vec<usize> = table
            .copies_of("", &every, None)
            .iter()
            .map(|copies| copies.members.len())
            .collect();
        assert_eq!(kept, [5]);
        // The same table answers for words and for folders.
        assert_eq!(table.files_with(&["final".to_string()]).ids(), files(&[4]));
        assert_eq!(
            table.files_below(&[vec!["b".to_string()]]).ids(),
            files(&[2, 5])
        );

        // The name that was searched is first; then the newest; then the better
        // path; then the lower document ID (`doc-095` for file 5).
        let by_name = ask(&conn, "final", &[passage(10)], None);
        assert_eq!(
            by_name,
            [CopyGroup {
                units: vec![(passage(10), Some(passage(40)))],
                joined: 1,
                others: 4,
                named: files(&[5, 2, 3, 1]),
            }]
        );
        let by_date = ask(&conn, "nothing", &[passage(10), passage(21)], None);
        assert_eq!(
            by_date,
            [CopyGroup {
                units: vec![
                    (passage(10), Some(passage(50))),
                    (passage(21), Some(passage(51))),
                ],
                joined: 2,
                others: 4,
                named: files(&[2, 3, 1, 4]),
            }]
        );

        // Only the files that the request may return.
        let filtered = ask(&conn, "nothing", &[passage(10)], Some(&[1, 3, 6]));
        assert_eq!(
            filtered,
            [CopyGroup {
                units: vec![(passage(10), Some(passage(30)))],
                joined: 1,
                others: 1,
                named: files(&[1]),
            }]
        );
        assert!(ask(&conn, "nothing", &[passage(10)], Some(&[1, 6])).is_empty());
        // No copy, no identity, the empty text, and a file without passages.
        let none = [
            passage(60),
            passage(70),
            passage(90),
            UnitRef::File(FileId(1)),
        ];
        assert!(ask(&conn, "nothing", &none, None).is_empty());
    }

    #[test]
    fn a_member_without_the_equal_passage_is_passed_over() {
        // SPEC-0010-R76: the shown member has the passage of the best placed
        // unit; a unit that it has no equal passage for is left out.
        let older = CopyFile {
            pages: &[1, 2],
            ..copy_file("older.pdf", 1, Some(7))
        };
        let newer = CopyFile {
            pages: &[1, 3],
            ..copy_file("newer.pdf", 2, Some(7))
        };
        let conn = copies_db(&[older, newer]);

        let shared = ask(&conn, "x", &[passage(10), passage(11)], None);
        assert_eq!(
            shared[0].units,
            [(passage(10), Some(passage(20))), (passage(11), None)]
        );
        let only_older = ask(&conn, "x", &[passage(11), passage(20)], None);
        assert_eq!(
            only_older[0].units,
            [
                (passage(11), Some(passage(11))),
                (passage(20), Some(passage(10)))
            ]
        );
        assert_eq!(only_older[0].named, files(&[2]));
    }

    proptest::proptest! {
        #[test]
        fn a_shown_copy_has_the_passage_that_was_found(
            rows in proptest::collection::vec(
                (0_u8..4, 0_i64..3, proptest::collection::vec(1_u8..4, 1..4)),
                2..10,
            ),
            picks in proptest::collection::vec(proptest::prelude::any::<proptest::sample::Index>(), 1..12),
            allowed in proptest::option::of(proptest::collection::vec(proptest::prelude::any::<bool>(), 10)),
        ) {
            // SPEC-0010-R76
            let names: Vec<String> = (0..rows.len()).map(|at| format!("f{at}.pdf")).collect();
            let table: Vec<CopyFile<'_>> = rows
                .iter()
                .zip(&names)
                .map(|((identity, modified, pages), name)| CopyFile {
                    pages,
                    // Identity 0 stands for none here.
                    ..copy_file(name, *modified, (*identity > 0).then_some(*identity))
                })
                .collect();
            let conn = copies_db(&table);
            let all: Vec<(i64, usize, u8)> = (1_i64..)
                .zip(&rows)
                .flat_map(|(id, (_, _, pages))| {
                    pages.iter().enumerate().map(move |(ordinal, &page)| (id, ordinal, page))
                })
                .collect();
            let id_of = |file: i64, ordinal: usize| passage(10 * file + ordinal as i64);
            let mut units: Vec<UnitRef> = Vec::new();
            for pick in &picks {
                let &(file, ordinal, _) = pick.get(&all);
                if !units.contains(&id_of(file, ordinal)) {
                    units.push(id_of(file, ordinal));
                }
            }
            let allowed: Option<Vec<i64>> = allowed.map(|keep| {
                (1_i64..).zip(&rows).zip(keep).filter(|(_, keep)| *keep).map(|((id, _), _)| id).collect()
            });
            let may = |file: i64| allowed.as_ref().is_none_or(|set| set.contains(&file));
            let row = |file: i64| &rows[file as usize - 1];
            let page_of = |unit: UnitRef| {
                let (file, ordinal) = (unit.id() / 10, (unit.id() % 10) as usize);
                (file, ordinal, row(file).2[ordinal])
            };
            let holds = |file: i64, ordinal: usize, page: u8| row(file).2.get(ordinal) == Some(&page);

            let groups = ask(&conn, "nothing", &units, allowed.as_deref());

            let mut grouped: Vec<UnitRef> = Vec::new();
            for group in &groups {
                // The best placed unit of a file that the request may return.
                let (best, best_stand) = group
                    .units
                    .iter()
                    .copied()
                    .find(|&(unit, _)| may(page_of(unit).0))
                    .unwrap_or(group.units[0]);
                let shown = page_of(best_stand.expect("the best unit is found")).0;
                let identity = row(page_of(best).0).0;
                proptest::prop_assert!(identity > 0);
                for &(asked, stand) in &group.units {
                    grouped.push(asked);
                    let (file, ordinal, page) = page_of(asked);
                    proptest::prop_assert_eq!(row(file).0, identity);
                    match stand {
                        Some(stand) => proptest::prop_assert_eq!(page_of(stand), (shown, ordinal, page)),
                        None => proptest::prop_assert!(!holds(shown, ordinal, page)),
                    }
                }
                // The first of the members, newest first and then by path, that
                // has the passage; at the latest the retrieved one.
                let (file, ordinal, page) = page_of(best);
                let mut members: Vec<i64> = (1..=rows.len() as i64)
                    .filter(|&member| may(member) && row(member).0 == identity)
                    .collect();
                members.sort_by_key(|&member| (-row(member).1, member));
                let expected = members
                    .iter()
                    .copied()
                    .find(|&member| member == file || holds(member, ordinal, page));
                proptest::prop_assert_eq!(shown, expected.unwrap_or(file));
                let others: Vec<FileId> = members
                    .iter()
                    .filter(|&&member| member != shown)
                    .map(|&member| FileId(member))
                    .collect();
                proptest::prop_assert_eq!(group.others, others.len());
                proptest::prop_assert_eq!(&group.named, &others);
            }
            // Every unit of a file with another file to choose from is grouped.
            for &unit in &units {
                let file = page_of(unit).0;
                let identity = row(file).0;
                let others = (1..=rows.len() as i64)
                    .any(|member| member != file && may(member) && row(member).0 == identity);
                if identity > 0 && may(file) && others {
                    proptest::prop_assert!(grouped.contains(&unit));
                }
            }
        }
    }

    /// The question about the copies of one pass: 440 units on 50,000 files of
    /// which 10,000 are copies of others (step S2.12). Run it with:
    ///
    /// ```text
    /// cargo test -p seeky-store --release --lib -- --ignored copy_question_latency --nocapture
    /// ```
    #[test]
    #[ignore = "microbenchmark; run explicitly with --ignored --release"]
    #[allow(clippy::print_stdout)]
    fn copy_question_latency() {
        let directory = tempfile::tempdir().unwrap();
        let mut connection = Connection::open(directory.path().join("copies.db")).unwrap();
        crate::schema::create_latest_schema(&mut connection, &crate::BackendDefaults::default())
            .unwrap();
        let transaction = connection.unchecked_transaction().unwrap();
        transaction
            .execute_batch(
                "INSERT INTO roots (id, path, created_at, watch_enabled)
                 VALUES ('r1', 'C:/docs', 0, 1);",
            )
            .unwrap();
        {
            let mut file = transaction
                .prepare(
                    "INSERT INTO files (id, doc_id, root_id, rel_path, path, title, ext,
                                        size, modified, indexed_at, content_hash)
                     VALUES (?1, ?2, 'r1', ?3, ?3, ?4, 'pdf', 1, ?5, 0, ?6)",
                )
                .unwrap();
            let mut passage = transaction
                .prepare(
                    "INSERT INTO passages (id, file_id, chunking_id, ordinal, text_zstd,
                                           start_offset, end_offset, text_hash)
                     VALUES (?1, ?2, 1, ?3, zeroblob(400), 0, 1, ?4)",
                )
                .unwrap();
            for id in 1..=50_000_i64 {
                // Files 40,001 to 50,000 repeat the text of files 1 to 10,000.
                let document = if id > 40_000 { id - 40_000 } else { id };
                let title = format!("Relatório anual de prestação de contas {document}");
                let rel_path = format!("pasta-{}/{}/{title}.pdf", id % 97, id % 13);
                let mut identity = [0_u8; 32];
                identity[..8].copy_from_slice(&document.to_le_bytes());
                identity[31] = 1;
                file.execute(rusqlite::params![
                    id,
                    format!("doc-{id}"),
                    rel_path,
                    title,
                    document % 5_000,
                    identity.as_slice()
                ])
                .unwrap();
                for ordinal in 0..4_i64 {
                    let mut hash = identity;
                    hash[30] = ordinal as u8;
                    passage
                        .execute(rusqlite::params![
                            id * 10 + ordinal,
                            id,
                            ordinal,
                            hash.as_slice()
                        ])
                        .unwrap();
                }
            }
        }
        transaction.commit().unwrap();
        let table = super::NameTable::load(&connection, 1).unwrap();
        let bytes = table.copies.group_of.len() * std::mem::size_of::<(i64, u32)>()
            + (table.copies.members.len() + table.copies.starts.len()) * 4;
        println!(
            "copies in the table: {} files, {bytes} bytes",
            table.copies.members.len()
        );
        // As on a read snapshot: one transaction over all the statements.
        let snapshot = connection.unchecked_transaction().unwrap();
        // 440 units, all of files that have a copy.
        let units: Vec<UnitRef> = (1..=440_i64)
            .map(|at| passage(at * 20 * 10 + at % 4))
            .collect();
        for query in ["relatorio prestacao contas", "zzz"] {
            let mut samples: Vec<f64> = (0..15)
                .map(|_| {
                    let started = std::time::Instant::now();
                    let groups =
                        crate::db::copy_groups(&snapshot, &table, query, &units, None).unwrap();
                    let elapsed = started.elapsed().as_secs_f64() * 1_000.0;
                    assert_eq!(std::hint::black_box(groups).len(), 440);
                    elapsed
                })
                .collect();
            samples.sort_by(f64::total_cmp);
            println!(
                "{query:?}: p50 {:.1} ms, max {:.1} ms",
                samples[samples.len() / 2],
                samples[samples.len() - 1]
            );
        }
    }

    #[test]
    fn folded_filename_table_matches_direct_sql_scan() {
        // ADR-0083 Decision 5: the in-memory folded filename table must return
        // identical file IDs, order, and scores as the direct SQLite scan.
        let conn = seed_scored_db(&[
            (
                1,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 31)",
                "contratos/2025/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
                "/Users/alice/Documents/contratos/2025/file1.pdf",
                "pdf",
                100,
            ),
            (
                2,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 31)",
                "contratos/2025/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).docx",
                "/Users/alice/Documents/contratos/2025/file2.docx",
                "docx",
                900,
            ),
            (
                3,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 131)",
                "arquivo/Acordo de Fornecimento — manutenção predial (cópia idêntica 131).pdf",
                "/Users/alice/Documents/arquivo/file3.pdf",
                "pdf",
                950,
            ),
            (
                4,
                "契約書 2026",
                "legal/契約書 2026.pdf",
                "/Users/alice/Documents/legal/file4.pdf",
                "pdf",
                200,
            ),
            (
                5,
                "report alpha",
                "finance/report alpha.txt",
                "/Users/alice/Documents/finance/file5.txt",
                "txt",
                300,
            ),
            (
                6,
                "report beta",
                "finance/report beta.txt",
                "/Users/alice/Documents/finance/file6.txt",
                "txt",
                300,
            ),
        ]);
        let table = super::NameTable::load(&conn, 42).unwrap();
        let subset = seeky_core::FileSet::new(vec![
            seeky_core::FileId(1),
            seeky_core::FileId(3),
            seeky_core::FileId(5),
        ]);
        for query in [
            "Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
            "ACORDO MANUTENCAO 31",
            "Acordo de Fornecimento em pdf",
            "contratos",
            "report",
            "契約書",
            "users alice",
            "report 3 alpha",
            "",
        ] {
            let direct = super::filename_files_scored(&conn, query, 40, None).unwrap();
            let cached = table.search(query, 40, None);
            assert_eq!(cached, direct, "unfiltered mismatch for {query:?}");

            let direct_sub = super::filename_files_scored(&conn, query, 40, Some(&subset)).unwrap();
            let cached_sub = table.search(query, 40, Some(&subset));
            assert_eq!(cached_sub, direct_sub, "filtered mismatch for {query:?}");
        }
    }
}
