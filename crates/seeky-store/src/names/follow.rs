//! How the table of names follows a commit by its difference (SPEC-0006-R77):
//! the rows of a part, the table of a large and a small part, and the cache that
//! knows which files the commits changed.

use super::places::{Arena, Places};
use super::{
    CopyTable, FoldedFileEntry, IdentityPrefix, NameTable, Part, fold_name, name_words, root_names,
    split_trailing_extension, text_column,
};
use crate::Result;
use crate::error::sqlite_to_store_error;
use crate::index::SharedConnection;
use rusqlite::{Connection, Row};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::num::NonZeroI64;
use std::sync::{Arc, Mutex};

/// The rows of the table of names for `FilenameScoring::Scored`
/// (SPEC-0006-R57): only `title`, root-relative `rel_path`, `ext`, and
/// `modified` — never `files.path` — so root and user home components never
/// match.
///
/// Each file is there once, with or without passages (R72). The first passage of
/// a file is a seek in the partial index of the ordinal 0. The identity is read
/// for the copies of R76. The order is that of the table: a file is found by its
/// ID without a map.
macro_rules! scored_scan {
    ($which:literal) => {
        concat!(
            "SELECT f.id, f.title, f.rel_path, f.ext, f.modified,
            (SELECT MIN(p.id) FROM passages p WHERE p.file_id = f.id AND p.ordinal = 0),
            f.root_id,
            f.content_hash
     FROM files f
     WHERE ",
            $which,
            "
     ORDER BY f.id"
        )
    };
}

/// Every row.
pub(super) const FILENAME_SCORED_SCAN_SQL: &str = scored_scan!("1");
/// The row of one file that a commit changed.
const FILENAME_SCORED_ROW_SQL: &str = scored_scan!("f.id = ?1");

/// The ID of each root of the database, and the folded name of its folder.
type RootNames = (Vec<String>, HashMap<String, u16>);

/// Builds a [`Part`] from rows and from entries of other parts, which are added
/// in the order of the file IDs.
struct Builder {
    // The fields of the part, whose lists of places are made at the end.
    entries: Vec<FoldedFileEntry>,
    titles: Arena,
    raw_titles: Arena,
    dirs: Arena,
    exts: Vec<String>,
    raw_exts: Vec<String>,
    roots: Vec<String>,
    identities: Vec<(IdentityPrefix, u32)>,
    /// An arena could not take a name.
    full: bool,
    /// Folders by their path as a row has it, so that a folder of many files is
    /// folded once.
    dirs_written: HashMap<String, u32>,
    /// Folders of copied entries, by their folded path.
    dirs_folded: HashMap<String, u32>,
    /// By `files.ext` and the extension of the table, with a NUL between them.
    ext_ids: HashMap<String, u16>,
    root_ids: HashMap<String, u16>,
    /// Reused for the keys of `ext_ids`.
    key: String,
}

impl Builder {
    fn new() -> Self {
        let mut dirs = Arena::new();
        // Number 0: an empty arena takes an empty name.
        let _ = dirs.push(|_| {});
        Self {
            entries: Vec::new(),
            titles: Arena::new(),
            raw_titles: Arena::new(),
            dirs,
            exts: vec![String::new()],
            raw_exts: vec![String::new()],
            roots: vec![String::new()],
            identities: Vec::new(),
            full: false,
            dirs_written: HashMap::new(),
            dirs_folded: HashMap::new(),
            ext_ids: HashMap::new(),
            root_ids: HashMap::new(),
            key: String::new(),
        }
    }

    /// The number of a folder that `write` folds, found by `known_as`.
    fn dir(
        dirs: &mut Arena,
        known: &mut HashMap<String, u32>,
        known_as: &str,
        write: impl FnOnce(&mut String),
    ) -> u32 {
        if known_as.is_empty() {
            0
        } else if let Some(&existing) = known.get(known_as) {
            existing
        } else if let Ok(next) = u32::try_from(dirs.len())
            && dirs.push(write).is_some()
        {
            known.insert(known_as.to_owned(), next);
            next
        } else {
            0
        }
    }

    /// The number of the extension `ext` of a file whose `files.ext` is `raw`.
    fn ext(&mut self, raw: &str, ext: &str) -> u16 {
        if raw.is_empty() && ext.is_empty() {
            return 0;
        }
        self.key.clear();
        self.key.extend([raw, "\0", ext]);
        if let Some(&existing) = self.ext_ids.get(self.key.as_str()) {
            return existing;
        }
        let Ok(next) = u16::try_from(self.exts.len()) else {
            return 0;
        };
        self.ext_ids.insert(self.key.clone(), next);
        self.exts.push(ext.to_owned());
        self.raw_exts.push(raw.to_owned());
        next
    }

    fn root(&mut self, name: &str) -> u16 {
        if name.is_empty() {
            return 0;
        }
        if let Some(&existing) = self.root_ids.get(name) {
            return existing;
        }
        let Ok(next) = u16::try_from(self.roots.len()) else {
            return 0;
        };
        self.root_ids.insert(name.to_owned(), next);
        self.roots.push(name.to_owned());
        next
    }

    /// Add one entry. `false`, also for every later one, when the arenas are
    /// full.
    fn push(
        &mut self,
        entry: FoldedFileEntry,
        identity: Option<IdentityPrefix>,
        title: impl FnOnce(&mut String),
        raw_title: &str,
    ) -> bool {
        // The titles of an entry have its number: the last steps that can end
        // the load stand together.
        self.full = self.full
            || self.titles.push(title).is_none()
            || self
                .raw_titles
                .push(|raw| raw.push_str(raw_title))
                .is_none();
        if self.full {
            return false;
        }
        if let Some(prefix) = identity
            && let Ok(at) = u32::try_from(self.entries.len())
        {
            self.identities.push((prefix, at));
        }
        self.entries.push(entry);
        true
    }

    /// Add the entry of a row of [`FILENAME_SCORED_SCAN_SQL`].
    fn push_row(&mut self, row: &Row<'_>, roots: &RootNames) -> Result<bool> {
        let file_id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
        let raw_title = text_column(row, 1)?;
        let rel_path = text_column(row, 2)?;
        let written_ext = text_column(row, 3)?;
        let raw_ext = written_ext.trim().trim_start_matches('.');
        let modified: i64 = row.get(4).map_err(sqlite_to_store_error)?;
        let passage_id: Option<i64> = row.get(5).map_err(sqlite_to_store_error)?;
        let passage_id = passage_id.and_then(NonZeroI64::new);
        let (names, index) = roots;
        let root = index.get(text_column(row, 6)?).copied().unwrap_or(0);
        let root = self.root(&names[usize::from(root)]);

        let dir_part = rel_path.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir);
        let dir_id = Self::dir(&mut self.dirs, &mut self.dirs_written, dir_part, |folded| {
            fold_name(dir_part, folded);
        });

        let fallback_ext = if raw_ext.is_empty() {
            let basename = rel_path
                .rsplit_once(['/', '\\'])
                .map_or(rel_path, |(_, base)| base);
            split_trailing_extension(basename).1
        } else {
            None
        };
        let file_ext = fallback_ext.as_deref().unwrap_or(raw_ext);
        let ext_id = self.ext(written_ext, &file_ext.to_ascii_lowercase());

        let identity = row
            .get_ref(7)
            .map_err(sqlite_to_store_error)?
            .as_blob_or_null()
            .map_err(|error| sqlite_to_store_error(error.into()))?;
        let identity =
            crate::db::stored_identity(identity).and_then(|hash| hash.first_chunk::<16>().copied());

        let entry = FoldedFileEntry {
            file_id,
            passage_id,
            modified,
            dir_id,
            ext_id,
            root,
        };
        Ok(self.push(
            entry,
            identity,
            |folded| fold_name(raw_title, folded),
            raw_title,
        ))
    }

    /// Add the entry `at` of `from`, whose names are folded already.
    fn push_copy(&mut self, from: &Part, at: usize, identity: Option<IdentityPrefix>) -> bool {
        let mut entry = from.entries[at];
        let dir = from.dirs.name(entry.dir_id as usize);
        entry.dir_id = Self::dir(&mut self.dirs, &mut self.dirs_folded, dir, |folded| {
            folded.push_str(dir);
        });
        let ext = usize::from(entry.ext_id);
        entry.ext_id = self.ext(&from.raw_exts[ext], &from.exts[ext]);
        entry.root = self.root(&from.roots[usize::from(entry.root)]);
        let title = from.titles.name(at);
        self.push(
            entry,
            identity,
            |folded| folded.push_str(title),
            from.raw_titles.name(at),
        )
    }

    fn finish(mut self) -> Part {
        self.identities.sort_unstable();
        self.identities.shrink_to_fit();
        let mut part = Part {
            title_places: Places::new(&self.titles),
            dir_places: Places::new(&self.dirs),
            ext_files: vec![0; self.exts.len()],
            entries: self.entries,
            titles: self.titles,
            raw_titles: self.raw_titles,
            dirs: self.dirs,
            exts: self.exts,
            raw_exts: self.raw_exts,
            roots: self.roots,
            identities: self.identities,
            words: 0,
            with_text: 0,
            doubled: Vec::new(),
        };
        let mut words = 0;
        let mut doubled = Vec::new();
        for at in 0..part.entries.len() {
            let stem = part.stem(at);
            words += name_words(stem).count() as u64;
            if stem.len() < part.titles.name(at).len() {
                doubled.push(at);
            }
            part.ext_files[usize::from(part.entries[at].ext_id)] += 1;
        }
        part.words = words;
        part.with_text = part
            .entries
            .iter()
            .filter(|entry| entry.passage_id.is_some())
            .count() as u64;
        part.doubled = doubled;
        part
    }
}

impl Part {
    /// Every file's folded title, interned directory, and extension from one
    /// pass over the reader's pinned SQLite transaction.
    fn load(conn: &Connection) -> Result<Self> {
        let roots = root_names(conn)?;
        let mut statement = conn
            .prepare(FILENAME_SCORED_SCAN_SQL)
            .map_err(sqlite_to_store_error)?;
        let mut rows = statement.query([]).map_err(sqlite_to_store_error)?;
        let mut builder = Builder::new();
        while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
            if !builder.push_row(row, &roots)? {
                break;
            }
        }
        Ok(builder.finish())
    }

    /// The entry of a file, when the part has one.
    pub(super) fn find(&self, file: i64) -> Option<usize> {
        self.entries
            .binary_search_by_key(&file, |entry| entry.file_id)
            .ok()
    }

    /// The identity of each entry.
    fn identity_of(&self) -> Vec<Option<IdentityPrefix>> {
        let mut identities = vec![None; self.entries.len()];
        for &(prefix, at) in &self.identities {
            identities[at as usize] = Some(prefix);
        }
        identities
    }
}

/// The entries of `left` and of `right` in the order of their file IDs, copied
/// into one part. An entry of `left` is left out when `keep` says so.
fn join_parts(left: &Part, keep: impl Fn(i64) -> bool, right: &Part) -> Part {
    let (left_identity, right_identity) = (left.identity_of(), right.identity_of());
    let mut builder = Builder::new();
    let mut new = right.entries.iter().enumerate().peekable();
    for (at, entry) in left.entries.iter().enumerate() {
        while let Some((other, _)) = new.next_if(|(_, other)| other.file_id < entry.file_id) {
            builder.push_copy(right, other, right_identity[other]);
        }
        if keep(entry.file_id) {
            builder.push_copy(left, at, left_identity[at]);
        }
    }
    for (other, _) in new {
        builder.push_copy(right, other, right_identity[other]);
    }
    builder.finish()
}

impl NameTable {
    /// The table of everything that `conn` reads, with an empty small part.
    pub(crate) fn load(conn: &Connection) -> Result<Self> {
        Ok(Self::of(
            Arc::new(Part::load(conn)?),
            Builder::new().finish(),
            Vec::new(),
        ))
    }

    /// The table of `large` with the files `changed`, sorted: their rows are in
    /// `small`, and their entries of `large` stand no more.
    fn of(large: Arc<Part>, small: Part, changed: Vec<i64>) -> Self {
        let gone: Vec<u32> = changed
            .iter()
            .filter_map(|&file| large.find(file))
            // The number of an entry fits, as in `identities`.
            .map(|at| at as u32)
            .collect();
        let gone_words: u64 = gone
            .iter()
            .map(|&at| name_words(large.stem(at as usize)).count() as u64)
            .sum();
        let gone_with_text = gone
            .iter()
            .filter(|&&at| large.entries[at as usize].passage_id.is_some())
            .count() as u64;
        let with_text = large.with_text - gone_with_text + small.with_text;
        let files = large.entries.len() - gone.len() + small.entries.len();
        let words = large.words - gone_words + small.words;
        let average_words = if files == 0 {
            0.0
        } else {
            words as f64 / files as f64
        };
        let mut stands = vec![true; large.entries.len()];
        for &at in &gone {
            stands[at as usize] = false;
        }
        // Both lists are sorted by identity, so that they are merged in one
        // pass.
        let base = large.entries.len() as u32;
        let mut ours = large
            .identities
            .iter()
            .copied()
            .filter(|&(_, at)| stands[at as usize])
            .peekable();
        let mut theirs = small
            .identities
            .iter()
            .map(|&(prefix, at)| (prefix, base + at))
            .peekable();
        let identities = std::iter::from_fn(|| match (ours.peek(), theirs.peek()) {
            (Some(left), Some(right)) if left > right => theirs.next(),
            (Some(_), _) => ours.next(),
            (None, _) => theirs.next(),
        });
        let copies = CopyTable::new(identities, |at| {
            let at = at as usize;
            match at.checked_sub(large.entries.len()) {
                Some(at) => small.entries[at].file_id,
                None => large.entries[at].file_id,
            }
        });
        Self {
            large,
            small,
            changed,
            gone,
            files,
            average_words,
            with_text,
            copies,
        }
    }

    /// The table of the state that `conn` reads, which differs from that of this
    /// table in the files `files` only, sorted. Only their rows are read. When
    /// more than `join_above` files differ from the large part, the two parts
    /// are joined.
    pub(super) fn follow(
        &self,
        conn: &Connection,
        files: &[i64],
        join_above: usize,
    ) -> Result<Self> {
        let roots = root_names(conn)?;
        let identity = self.small.identity_of();
        let mut statement = conn
            .prepare_cached(FILENAME_SCORED_ROW_SQL)
            .map_err(sqlite_to_store_error)?;
        let mut builder = Builder::new();
        let mut old = self.small.entries.iter().enumerate().peekable();
        for &file in files {
            while let Some((at, _)) = old.next_if(|(_, entry)| entry.file_id < file) {
                builder.push_copy(&self.small, at, identity[at]);
            }
            old.next_if(|(_, entry)| entry.file_id == file);
            // No row: the file was removed.
            let mut rows = statement.query([file]).map_err(sqlite_to_store_error)?;
            if let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
                builder.push_row(row, &roots)?;
            }
        }
        for (at, _) in old {
            builder.push_copy(&self.small, at, identity[at]);
        }
        let small = builder.finish();

        let mut changed = self.changed.clone();
        changed.extend_from_slice(files);
        changed.sort_unstable();
        changed.dedup();
        // One that was added and is gone again does not differ.
        changed.retain(|&file| self.large.find(file).is_some() || small.find(file).is_some());
        if changed.len() > join_above {
            let kept = |file| changed.binary_search(&file).is_err();
            let large = join_parts(&self.large, kept, &small);
            return Ok(Self::of(
                Arc::new(large),
                Builder::new().finish(),
                Vec::new(),
            ));
        }
        Ok(Self::of(Arc::clone(&self.large), small, changed))
    }

    /// The distinct non-empty `files.ext` of the files of the table, in byte
    /// order.
    pub(crate) fn extensions(&self) -> Vec<String> {
        let mut large = self.large.ext_files.clone();
        for &at in &self.gone {
            large[usize::from(self.large.entries[at as usize].ext_id)] -= 1;
        }
        let used = |part: &'_ Part, files: Vec<u32>| {
            part.raw_exts
                .iter()
                .zip(files)
                .filter(|(ext, files)| *files > 0 && !ext.is_empty())
                .map(|(ext, _)| ext.clone())
                .collect::<Vec<_>>()
        };
        let mut extensions: BTreeSet<String> = used(&self.large, large).into_iter().collect();
        extensions.extend(used(&self.small, self.small.ext_files.clone()));
        extensions.into_iter().collect()
    }
}

/// What a command changed of the table of names.
#[derive(Clone, Debug, Default)]
pub(crate) struct NameChanges {
    /// Files that were added or removed, or whose title, path, extension,
    /// modification time, root, identity, or first passage may differ.
    pub(crate) files: BTreeSet<i64>,
    /// A root was added or removed, or its removal was recorded: the table is
    /// loaded again.
    pub(crate) roots: bool,
}

impl NameChanges {
    pub(crate) fn add(&mut self, other: Self) {
        self.files.extend(other.files);
        self.roots |= other.roots;
    }
}

/// When the table differs from its large part in more files than this, the two
/// parts are joined. The writer keeps no more IDs either.
fn join_limit(large: usize) -> usize {
    (large / 50).max(1_000)
}

/// The files that the commits changed, the oldest first.
#[derive(Default)]
struct Log {
    /// Every change of a commit after `since`, up to `upto`, is here.
    since: u64,
    upto: u64,
    /// The commit and the file.
    files: VecDeque<(u64, i64)>,
}

impl Log {
    fn note(&mut self, commit: u64, changes: &NameChanges, keep: usize) {
        if changes.roots {
            self.files.clear();
            self.since = commit;
        } else if commit > self.upto + 1 {
            // Commits that were not told: nothing before this one is known.
            self.files.clear();
            self.since = commit - 1;
        }
        self.upto = self.upto.max(commit);
        if !changes.roots {
            self.files
                .extend(changes.files.iter().map(|&file| (commit, file)));
        }
        while self.files.len() > keep {
            if let Some((dropped, _)) = self.files.pop_front() {
                self.since = dropped;
            }
        }
    }

    /// Whether every change after `after`, up to `upto`, is known.
    fn covers(&self, after: u64, upto: u64) -> bool {
        self.since <= after && upto <= self.upto
    }

    /// The files that changed after `after`, up to `upto`, sorted, and the last
    /// commit that changed one.
    fn between(&self, after: u64, upto: u64) -> (Vec<i64>, u64) {
        let from = self.files.partition_point(|&(commit, _)| commit <= after);
        let mut last = after;
        let mut files: Vec<i64> = self
            .files
            .range(from..)
            .take_while(|&&(commit, _)| commit <= upto)
            .map(|&(commit, file)| {
                last = commit;
                file
            })
            .collect();
        files.sort_unstable();
        files.dedup();
        (files, last)
    }

    /// The first commit from which on no file changed up to `commit`.
    fn unchanged_since(&self, commit: u64) -> u64 {
        if !self.covers(commit, commit) {
            return commit;
        }
        let until = self.files.partition_point(|&(other, _)| other <= commit);
        until
            .checked_sub(1)
            .map_or(self.since, |last| self.files[last].0)
    }
}

/// The table of the newest state that was asked for. It is the table of every
/// commit from `since` to `upto`: no file changed between them.
struct Kept {
    table: Arc<NameTable>,
    since: u64,
    upto: u64,
}

#[derive(Default)]
struct Cached {
    kept: Option<Kept>,
    log: Log,
}

/// Per-store cache of the latest [`NameTable`], keyed by SQLite `commit_seq` so
/// that older snapshots never observe newer writes, and the files that the
/// commits changed.
#[derive(Clone, Default)]
pub(crate) struct NameTableCache {
    inner: Arc<Mutex<Cached>>,
}

impl NameTableCache {
    /// Note what the commit `commit` changes. To be called for every commit,
    /// before a reader can see it.
    pub(crate) fn note(&self, commit: u64, changes: &NameChanges) {
        if let Ok(mut cached) = self.inner.lock() {
            let large = cached
                .kept
                .as_ref()
                .map_or(0, |kept| kept.table.large.entries.len());
            cached.log.note(commit, changes, join_limit(large));
        }
    }

    /// The table of the state that `connection` reads, which is that of
    /// `commit`. Not to be called while the connection is in use.
    pub(crate) fn table(
        &self,
        connection: &SharedConnection,
        commit: u64,
    ) -> Result<Arc<NameTable>> {
        // The rows are read outside the lock: the writer takes it too.
        let mut from = None;
        if let Ok(mut cached) = self.inner.lock() {
            let Cached { kept, log } = &mut *cached;
            if let Some(kept) = kept {
                if kept.since <= commit && commit <= kept.upto {
                    return Ok(Arc::clone(&kept.table));
                }
                if commit > kept.upto && log.covers(kept.upto, commit) {
                    let (files, last) = log.between(kept.upto, commit);
                    if files.is_empty() {
                        kept.upto = commit;
                        return Ok(Arc::clone(&kept.table));
                    }
                    from = Some((Arc::clone(&kept.table), files, last));
                }
            }
        }
        let (table, since) = match from {
            Some((table, files, last)) => {
                let join_above = join_limit(table.large.entries.len());
                let table =
                    connection.with(|connection| table.follow(connection, &files, join_above))?;
                (Arc::new(table), Some(last))
            }
            None => (Arc::new(connection.with(NameTable::load)?), None),
        };
        if let Ok(mut cached) = self.inner.lock()
            && cached.kept.as_ref().is_none_or(|kept| kept.upto < commit)
        {
            let since = since.unwrap_or_else(|| cached.log.unchanged_since(commit));
            cached.kept = Some(Kept {
                table: Arc::clone(&table),
                since,
                upto: commit,
            });
        }
        Ok(table)
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut cached) = self.inner.lock() {
            cached.kept = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn is_populated(&self) -> bool {
        self.inner.lock().is_ok_and(|cached| cached.kept.is_some())
    }
}

#[cfg(test)]
mod tests;
