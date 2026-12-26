//! The names of files: the two modes of the `sql-filename` backend, the matcher
//! of the words of a query, the score of a name, and the table of names with its
//! cache (SPEC-0006-R45, R57, R72, SPEC-0010-R78 to R83).

mod evidence;
mod places;

use crate::Result;
use crate::error::sqlite_to_store_error;
use crate::index::{MAX_INLINE_FILE_BINDS, SharedConnection, push_file_predicate};
use evidence::Evidence;
use places::{Arena, Places};
use rusqlite::Connection;
use seeky_core::{
    Concept, ConceptKind, FileId, FileSet, FilenameQuery, MAX_CONCEPTS, NameAnswer, NameHit,
    PassageId, UnitRef, WordStart, pieces,
};
use std::num::NonZeroI64;
use std::ops::BitOr;
use std::sync::Arc;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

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
        crate::fold::fold_into(raw_title, &mut title);
        crate::fold::fold_into(text_column(row, 2)?, &mut path);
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

/// The rows of the table of names for `FilenameScoring::Scored`
/// (SPEC-0006-R57): only `title`, root-relative `rel_path`, `ext`, and
/// `modified` — never `files.path` — so root and user home components never
/// match.
///
/// Each file is there once, with or without passages (R72). The first passage of
/// a file is a seek in the partial index of the ordinal 0. The identity is read
/// for the copies of R76. The order is that of the table: a file is found by its
/// ID without a map.
const FILENAME_SCORED_SCAN_SQL: &str = "SELECT f.id, f.title, f.rel_path, f.ext, f.modified,
            (SELECT MIN(p.id) FROM passages p WHERE p.file_id = f.id AND p.ordinal = 0),
            f.root_id,
            f.content_hash
     FROM files f
     WHERE 1
     ORDER BY f.id";

/// Weight of directory-segment IDF coverage relative to title IDF coverage.
const SCORED_DIR_WEIGHT: f64 = 0.5;
/// Bonus when the folded query stem equals the folded title stem.
const SCORED_STEM_BONUS: f64 = 0.25;
/// Bonus when the query's trailing extension matches the file's extension.
const SCORED_EXT_BONUS: f64 = 0.15;

/// Stands in the folded text of a title and of a folder name where two pieces of
/// one word meet (SPEC-0010-R80). It is no letter and no digit, so a piece ends
/// at it. The exact searches, which read whole words, pass over it.
const PIECE_MARK: char = '\u{1f}';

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

/// Append `name` as the table keeps it: folded, with a mark where the pieces of
/// a word meet. The pieces are read from the name as it is written, because the
/// capitals say where one starts.
fn fold_name(name: &str, folded: &mut String) {
    let in_run = |character: char| character.is_alphanumeric() || is_combining_mark(character);
    // Most names have no word of two pieces: they are folded in one call.
    let whole = !name.contains(PIECE_MARK)
        && name
            .split(|c| !in_run(c))
            .all(|run| pieces(run).nth(1).is_none());
    if whole {
        crate::fold::fold_into(name, folded);
        return;
    }
    let mut rest = name;
    while !rest.is_empty() {
        let (between, from) = rest.split_at(rest.find(in_run).unwrap_or(rest.len()));
        let end = from.find(|c| !in_run(c)).unwrap_or(from.len());
        let (run, after) = from.split_at(end);
        // A name that holds the mark itself says nothing about pieces.
        for (at, part) in between.split(PIECE_MARK).enumerate() {
            if at > 0 {
                folded.push(' ');
            }
            crate::fold::fold_into(part, folded);
        }
        for (at, piece) in pieces(run).enumerate() {
            if at > 0 {
                folded.push(PIECE_MARK);
            }
            crate::fold::fold_into(piece, folded);
        }
        rest = after;
    }
}

/// The words of a folded name, each with the marks between its pieces.
fn name_words(folded: &str) -> impl DoubleEndedIterator<Item = &str> + Clone {
    folded
        .split(|character: char| !character.is_alphanumeric() && character != PIECE_MARK)
        .filter(|word| !word.is_empty())
}

/// Whether a word of a folded name, its marks aside, is `word`.
fn same_word(name: &str, word: &str) -> bool {
    let mut rest = word;
    name.split(PIECE_MARK)
        .all(|piece| match rest.strip_prefix(piece) {
            Some(after) => {
                rest = after;
                true
            }
            None => false,
        })
        && rest.is_empty()
}

/// What a name holds of the concepts, one bit for each.
#[derive(Clone, Copy, Default)]
struct Found {
    /// Equal to the word itself.
    word: u64,
    /// Equal to another of its forms.
    other: u64,
    /// The beginning of a word. Whether that counts is known when all names
    /// were read (SPEC-0010-R82).
    begins: u64,
}

impl Found {
    /// The concepts that the name has a form of.
    fn equal(self) -> u64 {
        self.word | self.other
    }

    /// The concepts that the name has, when `by_start` may match by their start.
    fn held(self, by_start: u64) -> u64 {
        self.equal() | (self.begins & by_start)
    }

    /// Note that `form` stands at the name: equal to a piece when `equal`,
    /// else its beginning.
    #[inline]
    fn add(&mut self, form: &NameForm, equal: bool) {
        let bit = 1_u64 << form.concept;
        match equal {
            true if form.itself => self.word |= bit,
            true => self.other |= bit,
            false if form.by_start => self.begins |= bit,
            false => {}
        }
    }
}

impl BitOr for Found {
    type Output = Self;

    fn bitor(self, with: Self) -> Self {
        Self {
            word: self.word | with.word,
            other: self.other | with.other,
            begins: self.begins | with.begins,
        }
    }
}

/// Whether the character that starts at the byte `at` of `text` is a letter or a
/// digit, and its length. Nothing starts at the end.
#[inline]
fn character_at(text: &str, at: usize) -> (bool, usize) {
    match text.as_bytes().get(at) {
        Some(byte) if byte.is_ascii() => (byte.is_ascii_alphanumeric(), 1),
        Some(_) => text[at..]
            .chars()
            .next()
            .map_or((false, 1), |c| (c.is_alphanumeric(), c.len_utf8())),
        None => (false, 1),
    }
}

/// Whether `wanted`, a token or several with one space between them, stands at
/// `name`, which begins at a piece: `true` when its last token ends where a
/// piece ends, `false` when it only begins one. A token is a piece, or pieces of
/// one word in a row.
#[inline]
fn stands(wanted: &[u8], name: &str) -> Option<bool> {
    // UTF-8 bytes are equal exactly when the characters are, and the mark is a
    // byte that no other character holds.
    let bytes = name.as_bytes();
    let mut end = 0;
    for &byte in wanted {
        if byte == b' ' {
            if character_at(name, end).0 {
                return None;
            }
            let rest = name[end..].trim_start_matches(|c: char| !c.is_alphanumeric());
            end = name.len() - rest.len();
            continue;
        }
        end += usize::from(bytes.get(end) == Some(&(PIECE_MARK as u8)));
        if bytes.get(end) != Some(&byte) {
            return None;
        }
        end += 1;
    }
    Some(!character_at(name, end).0)
}

/// One form of a concept as the names are asked for it.
#[derive(Clone)]
struct NameForm {
    /// One token, or several in a row with one space between them; folded and
    /// never empty.
    text: String,
    /// The bytes of the first token.
    first: usize,
    /// The first bytes of the first token, up to sixteen, and which bytes of a
    /// word of sixteen they are.
    head: u128,
    mask: u128,
    concept: usize,
    /// Whether this is the word itself.
    itself: bool,
    /// Whether it may match the start of a word.
    by_start: bool,
}

impl NameForm {
    /// A form of `text`, which is not empty, with no flag set.
    fn new(text: String, concept: usize) -> Self {
        let first = text.find(' ').unwrap_or(text.len());
        let (mut head, mut mask) = ([0_u8; 16], [0_u8; 16]);
        let length = first.min(16);
        head[..length].copy_from_slice(&text.as_bytes()[..length]);
        mask[..length].fill(u8::MAX);
        Self {
            text,
            first,
            head: u128::from_le_bytes(head),
            mask: u128::from_le_bytes(mask),
            concept,
            itself: false,
            by_start: false,
        }
    }

    /// The list of the places where the first token can stand.
    fn pair(&self) -> (u8, u8) {
        let bytes = self.text.as_bytes();
        let second = bytes.get(1).copied().filter(|&byte| byte != b' ');
        (bytes[0], second.unwrap_or(0))
    }

    /// Whether the form is one byte that may match by its start: a piece that
    /// starts with it can go on in any way.
    fn is_open_byte(&self) -> bool {
        self.text.len() == 1 && self.by_start
    }

    /// [`stands`], of the whole form. Sixteen bytes of the name, compared at
    /// once, answer for most forms of a list.
    #[inline]
    fn stands_at(&self, name: &str) -> Option<bool> {
        if let Some(chunk) = name.as_bytes().first_chunk::<16>() {
            let differ = (u128::from_le_bytes(*chunk) ^ self.head) & self.mask;
            if differ != 0 {
                // A mark is passed over, so it rules nothing out.
                if chunk[differ.trailing_zeros() as usize / 8] != PIECE_MARK as u8 {
                    return None;
                }
            } else if self.first == self.text.len() && self.first <= 16 {
                return Some(!character_at(name, self.first).0);
            }
        }
        stands(self.text.as_bytes(), name)
    }
}

/// Forms, looked up by the first bytes of their first token.
struct Forms {
    /// By their pair.
    ordered: Vec<NameForm>,
    /// Where the forms of each first byte start in `ordered`.
    from: [u32; 257],
}

impl Forms {
    fn new(mut ordered: Vec<NameForm>) -> Self {
        ordered.sort_by_key(NameForm::pair);
        let mut from = [0_u32; 257];
        for form in &ordered {
            from[usize::from(form.pair().0) + 1] += 1;
        }
        for byte in 1..from.len() {
            from[byte] += from[byte - 1];
        }
        Self { ordered, from }
    }

    /// Add to `found`, one for each name of `arena`, what stands at the places
    /// of its pieces. Each list is read once, for all forms of its pair.
    /// `in_name` compares a form of several tokens, whose first one stands at
    /// that byte of that name, without leaving the name.
    fn look_up(
        &self,
        arena: &Arena,
        places: &Places,
        found: &mut [Found],
        mut in_name: impl FnMut(usize, usize, &NameForm) -> Option<bool>,
    ) {
        for group in self.ordered.chunk_by(|a, b| a.pair() == b.pair()) {
            let (first, second) = group[0].pair();
            // A byte that may match by its start stands in every list of it.
            let last = if group.iter().any(NameForm::is_open_byte) {
                u8::MAX
            } else {
                second
            };
            for second in second..=last {
                let mut name = 0;
                for &place in places.of(first, second) {
                    let rest = arena.from(place);
                    for form in group {
                        let answer = if form.first == form.text.len() {
                            form.stands_at(rest)
                        } else if stands(&form.text.as_bytes()[..form.first], rest) == Some(true) {
                            let (at, offset) = arena.owner(name, place);
                            name = at;
                            in_name(at, offset, form)
                        } else {
                            None
                        };
                        if let Some(equal) = answer
                            && (equal || form.by_start)
                        {
                            name = arena.owner(name, place).0;
                            found[name].add(form, equal);
                        }
                    }
                }
            }
        }
    }

    /// Add what stands at the pieces of `name` that start before `until`.
    fn scan(&self, name: &str, until: usize, found: &mut Found) {
        if self.ordered.is_empty() {
            return;
        }
        let mut at_start = true;
        let mut next = 0;
        while next < name.len().min(until) {
            let at = next;
            let (letter, length) = character_at(name, at);
            next += length;
            if !letter {
                at_start = true;
                continue;
            }
            if !std::mem::take(&mut at_start) {
                continue;
            }
            // The other characters of a piece start nothing.
            while name
                .as_bytes()
                .get(next)
                .is_some_and(u8::is_ascii_alphanumeric)
            {
                next += 1;
            }
            let byte = usize::from(name.as_bytes()[at]);
            let forms = &self.ordered[self.from[byte] as usize..self.from[byte + 1] as usize];
            for form in forms {
                let bit = 1_u64 << form.concept;
                // What the name is known to have needs no second look.
                let known = if form.itself { found.word } else { found.other };
                if known & bit != 0 {
                    continue;
                }
                if let Some(equal) = form.stands_at(&name[at..]) {
                    found.add(form, equal);
                }
            }
        }
    }

    /// Whether the last token of a form can stand in the extension.
    fn may_end_in(&self, ext: &str) -> bool {
        self.ordered.iter().any(|form| {
            form.text
                .rsplit(' ')
                .next()
                .is_some_and(|last| ext.contains(last))
        })
    }
}

/// The forms of a query as the names are asked for them.
struct NameForms {
    /// The forms that stand in one name.
    inside: Forms,
    /// The forms of several tokens, which can also run from the title into the
    /// extension.
    into_ext: Forms,
    /// The forms of paths, which are asked of the folders, the title, and the
    /// extension as one text.
    paths: Forms,
}

/// What the names are asked for.
struct NameQuery<'q> {
    concepts: &'q [Concept],
    forms: NameForms,
    /// The folded name that the text ends in, without folders and extension,
    /// for the bonus of an equal stem.
    stem: String,
    /// The last letter or digit of `stem`.
    last: Option<char>,
    /// The extension that the text ends in.
    ext: Option<String>,
    /// The concepts whose number orders the files before their score: the
    /// codes, when the query asks for them first (SPEC-0010-R88); else none.
    first: u64,
}

impl<'q> NameQuery<'q> {
    /// `None` when there is no word to search.
    fn new(query: &'q FilenameQuery) -> Option<Self> {
        let concepts = &query.concepts[..query.concepts.len().min(MAX_CONCEPTS)];
        if concepts.is_empty() {
            return None;
        }
        let (mut inside, mut into_ext, mut paths) = (Vec::new(), Vec::new(), Vec::new());
        for (at, concept) in concepts.iter().enumerate() {
            for (number, form) in concept.forms.iter().enumerate() {
                let text = folded_form(form);
                if text.is_empty() {
                    continue;
                }
                let typed_code = concept.kind.is_code() && concept.start == WordStart::Typing;
                let form = NameForm {
                    itself: number == 0,
                    by_start: concept.start != WordStart::Never && (number == 0 || typed_code),
                    ..NameForm::new(text, at)
                };
                if concept.kind == ConceptKind::Path {
                    paths.push(form);
                    continue;
                }
                if form.text.contains(' ') {
                    into_ext.push(form.clone());
                }
                inside.push(form);
            }
        }
        let (stem, ext) = split_trailing_extension(query.text.trim());
        let stem = crate::fold::fold_token(stem);
        let stem = stem
            .rsplit_once(['/', '\\'])
            .map_or(stem.as_str(), |(_, base)| base)
            .trim()
            .to_owned();
        let first = concepts
            .iter()
            .enumerate()
            .filter(|(_, concept)| query.codes_first && concept.kind.is_code())
            .fold(0, |mask, (at, _)| mask | (1 << at));
        Some(Self {
            first,
            concepts,
            forms: NameForms {
                inside: Forms::new(inside),
                into_ext: Forms::new(into_ext),
                paths: Forms::new(paths),
            },
            last: last_character(&stem),
            stem,
            ext,
        })
    }

    /// The bit of every concept.
    fn all(&self) -> u64 {
        u64::MAX >> (64 - self.concepts.len())
    }

    /// The concepts that may match the start of a word, after `seen`, what all
    /// names hold (SPEC-0010-R82).
    fn by_start(&self, seen: Found) -> u64 {
        let mut by_start = 0;
        for (at, concept) in self.concepts.iter().enumerate() {
            let bit = 1_u64 << at;
            let has = |form: &str| {
                let found = if concept.forms.first().is_some_and(|word| word == form) {
                    seen.word
                } else {
                    seen.other
                };
                found & bit != 0
            };
            if concept.by_its_start(has) {
                by_start |= bit;
            }
        }
        by_start
    }
}

/// The tokens of a form folded like a name, with one space between them.
fn folded_form(form: &str) -> String {
    form.split(' ')
        .map(crate::fold::fold_token)
        .filter(|token| !token.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What one extension of the table is to a query.
struct ExtName {
    /// The extension as a word of a name, marked like a title.
    marked: String,
    found: Found,
    /// The concepts of which a form is the whole extension (SPEC-0006-R75).
    whole: u64,
    /// Whether forms in a row can end in it.
    into_ext: bool,
    /// Whether the text of the query ends in it.
    asked: bool,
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

/// The last letter or digit of a folded name. Two names of the same words end
/// in the same one, so most names need no comparison of their words.
fn last_character(folded: &str) -> Option<char> {
    folded.chars().rev().find(|c| c.is_alphanumeric())
}

/// Whether the words of a folded stem of a name are those of the folded stem of
/// the query (ignoring punctuation such as `—`, `()`, `_`, or `-`).
fn stem_tokens_equal(name: &str, query: &str) -> bool {
    // From the end, where the names of numbered files and versions differ.
    let mut a = name_words(name).rev();
    let mut b = name_words(query).rev();
    let mut matched_any = false;
    loop {
        match (a.next(), b.next()) {
            (Some(x), Some(y)) if same_word(x, y) => matched_any = true,
            (None, None) => return matched_any,
            _ => return false,
        }
    }
}

/// A folded title without its extension, whose pieces may be marked.
fn strip_folded_extension<'a>(folded_title: &'a str, ext: &str) -> &'a str {
    if ext.is_empty() {
        return folded_title;
    }
    let mut rest = folded_title
        .char_indices()
        .rev()
        .filter(|&(_, character)| character != PIECE_MARK);
    let ends = ext.chars().rev().all(|wanted| {
        rest.next()
            .is_some_and(|(_, character)| character.eq_ignore_ascii_case(&wanted))
    });
    match rest.next() {
        Some((at, '.')) if ends && at > 0 => &folded_title[..at],
        _ => folded_title,
    }
}

/// The unit of a file in the text path: its first passage, else the file.
fn name_unit(file: FileId, passage: Option<i64>) -> UnitRef {
    passage.map_or(UnitRef::File(file), |id| UnitRef::Passage(PassageId(id)))
}

/// One file. Its titles stand at its number in the arenas of the table.
#[derive(Clone, Copy)]
struct FoldedFileEntry {
    file_id: i64,
    /// `None` for a file without a passage.
    passage_id: Option<NonZeroI64>,
    modified: i64,
    dir_id: u32,
    ext_id: u16,
    root: u16,
}

/// Snapshot-pinned in-memory folded filename table for `FilenameScoring::Scored`
/// (ADR-0083 Decision 5 fallback for the 30 ms S1 budget at 100k files).
///
/// Built lazily from one pass over `FILENAME_SCORED_SCAN_SQL` on the reader's
/// own SQLite transaction, keyed by `commit_seq` so every snapshot observes
/// only its committed state (SPEC-0006-R21), and cleared on memory pressure
/// and shutdown. A search reads it by the places of the pieces of its names
/// (`places`), not name by name.
pub(crate) struct NameTable {
    commit_seq: u64,
    entries: Vec<FoldedFileEntry>,
    /// The folded and marked title of each entry.
    titles: Arena,
    title_places: Places,
    raw_titles: Arena,
    /// Interned folded and marked `rel_path` directory segments; number 0 is
    /// no folder.
    dirs: Arena,
    dir_places: Places,
    /// Interned lowercase ASCII file extensions (`exts[0] == ""`).
    exts: Vec<String>,
    /// The folded last component of the path of each root (`roots[0] == ""`).
    roots: Vec<String>,
    /// The files that have copies.
    copies: CopyTable,
    /// The words of all names without their extension, divided by the number
    /// of files (SPEC-0006-R75).
    average_words: f64,
    /// The files that have a passage.
    with_text: u64,
    /// The entries whose title ends in its extension, as `a.pdf.pdf` gives,
    /// in their order. There are few, so nothing is kept for each file.
    doubled: Vec<usize>,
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
        let mut titles = Arena::new();
        let mut raw_titles = Arena::new();
        let mut dirs = Arena::new();
        // Number 0: an empty arena takes an empty name.
        let _ = dirs.push(|_| {});
        let mut dir_index: std::collections::HashMap<String, u32> =
            std::collections::HashMap::new();
        let mut exts: Vec<String> = vec![String::new()];
        let mut ext_index: std::collections::HashMap<String, u16> =
            std::collections::HashMap::new();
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

            let dir_part = rel_path.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir);
            // Looked up as it is written, so that a folder of many files is
            // folded once.
            let dir_id = if dir_part.is_empty() {
                0
            } else if let Some(&existing) = dir_index.get(dir_part) {
                existing
            } else if let Ok(next_id) = u32::try_from(dirs.len())
                && dirs.push(|folded| fold_name(dir_part, folded)).is_some()
            {
                dir_index.insert(dir_part.to_owned(), next_id);
                next_id
            } else {
                0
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

            // The titles of an entry have its number: the last steps that
            // can end the load stand together.
            if titles.push(|folded| fold_name(raw_title, folded)).is_none()
                || raw_titles.push(|raw| raw.push_str(raw_title)).is_none()
            {
                break;
            }
            entries.push(FoldedFileEntry {
                file_id,
                passage_id,
                modified,
                dir_id,
                ext_id,
                root,
            });
        }

        let copies = CopyTable::new(identities, &entries);
        let title_places = Places::new(&titles);
        let dir_places = Places::new(&dirs);
        let mut table = Self {
            commit_seq,
            entries,
            titles,
            title_places,
            raw_titles,
            dirs,
            dir_places,
            exts,
            roots,
            copies,
            average_words: 0.0,
            with_text: 0,
            doubled: Vec::new(),
        };
        table.with_text = table
            .entries
            .iter()
            .filter(|entry| entry.passage_id.is_some())
            .count() as u64;
        let mut words = 0;
        let mut doubled = Vec::new();
        for at in 0..table.entries.len() {
            let stem = table.stem(at);
            words += name_words(stem).count();
            if stem.len() < table.titles.name(at).len() {
                doubled.push(at);
            }
        }
        table.doubled = doubled;
        if !table.entries.is_empty() {
            table.average_words = words as f64 / table.entries.len() as f64;
        }
        Ok(table)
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
        let fold = |text: &String| crate::fold::fold_token(text);
        let words: Vec<String> = words.iter().map(fold).collect();
        let exts: Vec<String> = self.exts.iter().map(fold).collect();
        // Once per interned folder, not per file.
        let in_folder: Vec<bool> = self
            .dirs
            .names()
            .map(|dir| components(dir).any(|name| holds(name_words(name), &words)))
            .collect();
        FileSet::new(
            self.entries
                .iter()
                .enumerate()
                .filter(|&(at, entry)| {
                    let ext = exts.get(usize::from(entry.ext_id));
                    let file_name = name_words(self.titles.name(at))
                        .chain(name_words(ext.map_or("", String::as_str)));
                    in_folder.get(entry.dir_id as usize) == Some(&true) || holds(file_name, &words)
                })
                .map(|(_, entry)| FileId(entry.file_id))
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
                .names()
                .map(|dir| holds(components(dir), chain))
                .collect(),
            after_root: self
                .dirs
                .names()
                .map(|dir| starts(components(dir), rest))
                .collect(),
            root: self.roots.iter().map(|root| root == first).collect(),
        }
    }

    /// What `title`, the stem of the title of an entry, holds: what stands in
    /// it, the forms that run from it into the extension, and the paths.
    /// `buffer` is reused.
    fn stem_found(
        &self,
        forms: &NameForms,
        entry: &FoldedFileEntry,
        ext: &ExtName,
        stem: &str,
        buffer: &mut String,
    ) -> Found {
        let mut found = Found::default();
        forms.inside.scan(stem, usize::MAX, &mut found);
        if ext.into_ext {
            buffer.clear();
            buffer.extend([stem, " ", &ext.marked]);
            forms.into_ext.scan(buffer, stem.len(), &mut found);
        }
        self.scan_paths(forms, entry, ext, stem, buffer, &mut found);
        found
    }

    /// Add the paths that stand in the folders, the stem, and the extension of
    /// an entry as one text. They have no list of places: a path runs over the
    /// names, so every file is asked.
    fn scan_paths(
        &self,
        forms: &NameForms,
        entry: &FoldedFileEntry,
        ext: &ExtName,
        stem: &str,
        buffer: &mut String,
        found: &mut Found,
    ) {
        if forms.paths.ordered.is_empty() {
            return;
        }
        buffer.clear();
        buffer.extend([self.dirs.name(entry.dir_id as usize), "/", stem]);
        let until = buffer.len();
        buffer.extend([" ", &ext.marked]);
        forms.paths.scan(buffer, until, found);
    }

    /// The title of an entry without its extension.
    fn stem(&self, at: usize) -> &str {
        let ext = &self.exts[usize::from(self.entries[at].ext_id)];
        strip_folded_extension(self.titles.name(at), ext)
    }

    /// What the title of each entry holds, apart from its extension alone.
    fn titles_found(&self, query: &NameQuery<'_>, exts: &[ExtName]) -> Vec<Found> {
        let mut found = vec![Found::default(); self.entries.len()];
        let mut buffer = String::new();
        query.forms.inside.look_up(
            &self.titles,
            &self.title_places,
            &mut found,
            |at, offset, form| {
                let inside = form.stands_at(&self.titles.name(at)[offset..]);
                let ext = &exts[usize::from(self.entries[at].ext_id)];
                if inside == Some(true) || !ext.into_ext {
                    return inside;
                }
                let Some(rest) = self.stem(at).get(offset..).filter(|rest| !rest.is_empty()) else {
                    return inside;
                };
                buffer.clear();
                buffer.extend([rest, " ", &ext.marked]);
                form.stands_at(&buffer).max(inside)
            },
        );
        if !query.forms.paths.ordered.is_empty() {
            for (at, (entry, found)) in self.entries.iter().zip(&mut found).enumerate() {
                let ext = &exts[usize::from(entry.ext_id)];
                self.scan_paths(&query.forms, entry, ext, self.stem(at), &mut buffer, found);
            }
        }
        found
    }

    /// What each interned folder path holds, in one folder name.
    fn dirs_found(&self, query: &NameQuery<'_>) -> Vec<Found> {
        let mut found = vec![Found::default(); self.dirs.len()];
        query.forms.inside.look_up(
            &self.dirs,
            &self.dir_places,
            &mut found,
            |at, offset, form| {
                let rest = &self.dirs.name(at)[offset..];
                let end = rest.find(['/', '\\']).unwrap_or(rest.len());
                form.stands_at(&rest[..end])
            },
        );
        found
    }

    /// What all names say, before a file is scored: which words may be matched
    /// by their start, decided by the names of the whole index
    /// (SPEC-0010-R82), the weight of each concept among the files of `files`
    /// (SPEC-0006-R57), and the files of the whole table that have each concept
    /// (R75).
    fn weigh(&self, query: &NameQuery<'_>, files: Option<&FileSet>) -> Weighed {
        // Once per interned extension, not per file.
        let exts: Vec<ExtName> = self
            .exts
            .iter()
            .map(|ext| {
                let mut marked = String::new();
                fold_name(ext, &mut marked);
                let mut found = Found::default();
                query.forms.inside.scan(&marked, usize::MAX, &mut found);
                let whole = query
                    .forms
                    .inside
                    .ordered
                    .iter()
                    .filter(|form| {
                        form.stands_at(&marked) == Some(true)
                            && same_word(&marked, &form.text.replace(' ', ""))
                    })
                    .fold(0, |whole, form| whole | 1_u64 << form.concept);
                ExtName {
                    found,
                    whole,
                    into_ext: query.forms.into_ext.may_end_in(ext),
                    asked: !ext.is_empty() && query.ext.as_deref() == Some(ext.as_str()),
                    marked,
                }
            })
            .collect();
        let dirs = self.dirs_found(query);
        let titles = self.titles_found(query, &exts);
        let seen = exts
            .iter()
            .map(|ext| ext.found)
            .chain(dirs.iter().copied())
            .chain(titles.iter().copied())
            .fold(Found::default(), Found::bitor);
        let mut weighed = Weighed {
            by_start: query.by_start(seen),
            titles,
            dirs,
            exts,
            idf: [0.0; MAX_CONCEPTS],
            total_idf: 0.0,
            with: [0; MAX_CONCEPTS],
        };

        let mut total_docs = 0_u64;
        let mut df = [0_u64; MAX_CONCEPTS];
        // `with` differs from `df` in few files, so only the differences are
        // counted: what only the order counts, and the files outside `files`.
        let mut only_ordered = [0_u64; MAX_CONCEPTS];
        let mut outside = [0_u64; MAX_CONCEPTS];
        let mut buffer = String::new();
        for (at, entry) in self.entries.iter().enumerate() {
            let allowed = files.is_none_or(|set| set.contains(FileId(entry.file_id)));
            let (title, dir) = self.masks(&weighed, at);
            let held = title | dir;
            let counted = self.named(query, &weighed, at, &mut buffer) | dir;
            if !allowed {
                count(&mut outside, counted);
                continue;
            }
            total_docs = total_docs.saturating_add(1);
            count(&mut df, held);
            count(&mut only_ordered, held & !counted);
        }
        for (at, with) in weighed.with.iter_mut().enumerate() {
            *with = df[at] - only_ordered[at] + outside[at];
        }
        let doc_count = total_docs as f64;
        for (idf, df) in weighed.idf.iter_mut().zip(df).take(query.concepts.len()) {
            *idf = ((doc_count + 1.0) / (df as f64 + 1.0)).ln() + 1.0;
            weighed.total_idf += *idf;
        }
        weighed
    }

    /// The concepts of the title, the extension, and the paths of a file, and
    /// those of its folder names.
    #[inline]
    fn masks(&self, weighed: &Weighed, at: usize) -> (u64, u64) {
        let entry = &self.entries[at];
        let title = weighed.exts[usize::from(entry.ext_id)].found | weighed.titles[at];
        (
            title.held(weighed.by_start),
            weighed.dirs[entry.dir_id as usize].held(weighed.by_start),
        )
    }

    /// The concepts that the file name of an entry has as the score counts them
    /// (SPEC-0006-R75): its words and the paths, and the extension only when a
    /// form is the whole of it. `buffer` is reused.
    #[inline]
    fn named(
        &self,
        query: &NameQuery<'_>,
        weighed: &Weighed,
        at: usize,
        buffer: &mut String,
    ) -> u64 {
        let entry = &self.entries[at];
        let ext = &weighed.exts[usize::from(entry.ext_id)];
        let mut title = weighed.titles[at].held(weighed.by_start);
        // What a title has can come from the extension that it ends in, which
        // is no word of the name.
        if title != 0 && self.doubled.binary_search(&at).is_ok() {
            title = self
                .stem_found(&query.forms, entry, ext, self.stem(at), buffer)
                .held(weighed.by_start);
        }
        title | ext.whole
    }

    /// The score of a file; `None` when its names have no concept of the query.
    #[inline]
    fn score(&self, query: &NameQuery<'_>, weighed: &Weighed, at: usize) -> Option<f32> {
        let (title_mask, dir_mask) = self.masks(weighed, at);
        if title_mask | dir_mask == 0 {
            return None;
        }
        let entry = &self.entries[at];
        let file_ext = self.exts[usize::from(entry.ext_id)].as_str();
        let title_stem = strip_folded_extension(
            self.titles.name(at).trim(),
            query.ext.as_deref().unwrap_or(file_ext),
        );
        Some(compute_scored_filename_score(
            title_mask,
            dir_mask,
            last_character(title_stem) == query.last && stem_tokens_equal(title_stem, &query.stem),
            weighed.exts[usize::from(entry.ext_id)].asked,
            &weighed.idf[..query.concepts.len()],
            weighed.total_idf,
            query.ext.is_some(),
        ))
    }

    /// Run `FilenameScoring::Scored` entirely in memory against this snapshot.
    /// The answer keeps the table and what was read of the words, for the
    /// counts of any file (SPEC-0006-R75).
    pub(crate) fn search(
        self: &Arc<Self>,
        query: &FilenameQuery,
        limit: usize,
        files: Option<&FileSet>,
    ) -> NameAnswer {
        if limit == 0 || files.is_some_and(FileSet::is_empty) {
            return NameAnswer::default();
        }
        let Some(query) = NameQuery::new(query) else {
            return NameAnswer::default();
        };
        let cap = limit.clamp(1, 200);
        let weighed = self.weigh(&query, files);

        // How many of the codes that come first a file has.
        let codes = |at: usize| {
            if query.first == 0 {
                return 0;
            }
            let (title, dir) = self.masks(&weighed, at);
            ((title | dir) & query.first).count_ones()
        };
        // A score and the number of its entry.
        let order = |left: &(f32, usize), right: &(f32, usize)| {
            let left_entry = &self.entries[left.1];
            let right_entry = &self.entries[right.1];
            codes(right.1)
                .cmp(&codes(left.1))
                .then_with(|| right.0.total_cmp(&left.0))
                .then_with(|| right_entry.modified.cmp(&left_entry.modified))
                .then_with(|| {
                    self.raw_titles
                        .name(left.1)
                        .cmp(self.raw_titles.name(right.1))
                })
                .then_with(|| left_entry.file_id.cmp(&right_entry.file_id))
        };
        // The best `cap` are kept while the files are scored: a file behind the
        // last of them is dropped at once.
        let mut best: Vec<(f32, usize)> = Vec::with_capacity(2 * cap);
        let mut last: Option<(f32, usize)> = None;
        for (at, entry) in self.entries.iter().enumerate() {
            if files.is_some_and(|set| !set.contains(FileId(entry.file_id))) {
                continue;
            }
            let Some(score) = self.score(&query, &weighed, at) else {
                continue;
            };
            let candidate = (score, at);
            if last.is_some_and(|last| order(&candidate, &last).is_gt()) {
                continue;
            }
            best.push(candidate);
            if best.len() == 2 * cap {
                best.select_nth_unstable_by(cap - 1, order);
                best.truncate(cap);
                last = best.last().copied();
            }
        }
        best.sort_unstable_by(order);
        best.truncate(cap);

        // Asked of the hits only: it reads the title again, without its
        // extension.
        let mut buffer = String::new();
        let hits = best
            .into_iter()
            .map(|(score, at)| {
                let entry = &self.entries[at];
                let ext = &weighed.exts[usize::from(entry.ext_id)];
                let in_stem = self
                    .stem_found(&query.forms, entry, ext, self.stem(at), &mut buffer)
                    .held(weighed.by_start);
                let (_, in_dirs) = self.masks(&weighed, at);
                let file = FileId(entry.file_id);
                NameHit {
                    file,
                    unit: name_unit(file, entry.passage_id.map(NonZeroI64::get)),
                    score,
                    every_word: in_stem != 0
                        && in_stem | ext.found.held(weighed.by_start) | in_dirs == query.all(),
                }
            })
            .collect();
        NameAnswer {
            files: hits,
            evidence: Some(Arc::new(Evidence {
                table: Arc::clone(self),
                with: weighed.with[..query.concepts.len()].to_vec(),
                forms: query.forms,
                exts: weighed.exts,
                by_start: weighed.by_start,
            })),
        }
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

/// Whether `words` are the first items of `items`, their marks aside.
fn starts<'a>(mut items: impl Iterator<Item = &'a str>, words: &[String]) -> bool {
    words
        .iter()
        .all(|word| items.next().is_some_and(|item| same_word(item, word)))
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
        names.push(crate::fold::fold_token(name));
    }
    Ok((names, index))
}

/// What [`NameTable::weigh`] reads from all names.
struct Weighed {
    /// What the title of each entry holds, apart from its extension alone.
    titles: Vec<Found>,
    /// One for each interned folder path.
    dirs: Vec<Found>,
    /// One for each interned extension.
    exts: Vec<ExtName>,
    /// The concepts that match by their start too.
    by_start: u64,
    idf: [f64; MAX_CONCEPTS],
    total_idf: f64,
    /// For each concept, the files of the whole table whose name or folders
    /// have it, as the score counts them.
    with: [u64; MAX_CONCEPTS],
}

/// One more for each concept of `concepts`.
#[inline]
fn count<N: std::ops::AddAssign + From<u8>>(counts: &mut [N], mut concepts: u64) {
    while concepts != 0 {
        counts[concepts.trailing_zeros() as usize] += N::from(1);
        concepts &= concepts - 1;
    }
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
        query: &FilenameQuery,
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
        let query = NameQuery::new(query);
        let weighed = query.as_ref().map(|query| self.weigh(query, allowed));
        for copies in &mut found {
            for member in &mut copies.members {
                if let (Some(query), Some(weighed)) = (&query, &weighed) {
                    member.score = self.score(query, weighed, member.entry_idx).unwrap_or(0.0);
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
        crate::fold::fold_into(&term, &mut folded);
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
    use seeky_core::{
        Concept, ConceptKind, CopyGroup, FileId, FileSet, FilenameQuery, FilenameScoring,
        NameCounts, NameHit, PassageId, UnitRef, WordStart,
    };
    use std::sync::Arc;

    /// One concept as the analyzer gives it.
    fn concept(forms: &[&str], kind: ConceptKind, start: WordStart) -> Concept {
        Concept {
            word: forms[0].to_owned(),
            forms: forms.iter().map(|form| (*form).to_owned()).collect(),
            kind,
            start,
        }
    }

    /// An ordinary word that is not being typed, with its other forms.
    fn word(forms: &[&str]) -> Concept {
        concept(forms, ConceptKind::Word, WordStart::WhenAlone)
    }

    /// A query of these concepts, typed as their first words.
    fn asked(concepts: &[Concept]) -> FilenameQuery {
        let words: Vec<&str> = concepts.iter().map(|one| one.word.as_str()).collect();
        FilenameQuery {
            text: words.join(" "),
            concepts: concepts.to_vec(),
            scoring: FilenameScoring::Scored,
            codes_first: false,
        }
    }

    /// Plain words as the analyzer reads them, as far as these tests need it:
    /// cut at every sign, without function words unless there is nothing else,
    /// and the start of a word only for two or more letters.
    fn typed(text: &str) -> FilenameQuery {
        let words: Vec<String> = text
            .split(|character: char| !character.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(crate::fold::fold_token)
            .filter(|word| !word.is_empty())
            .collect();
        let only_function_words = words
            .iter()
            .all(|word| crate::function_words::is_function_word(word));
        let mut concepts: Vec<Concept> = Vec::new();
        for word in &words {
            if (!only_function_words && crate::function_words::is_function_word(word))
                || concepts.iter().any(|seen| seen.word == *word)
            {
                continue;
            }
            let start = if word.chars().count() >= 2 && word.chars().all(char::is_alphabetic) {
                WordStart::WhenAlone
            } else {
                WordStart::Never
            };
            concepts.push(concept(&[word.as_str()], ConceptKind::Word, start));
        }
        FilenameQuery {
            text: text.to_owned(),
            concepts,
            scoring: FilenameScoring::Scored,
            codes_first: false,
        }
    }

    /// The hits of the table of names, which the reference has to give too.
    fn searched(
        conn: &Connection,
        query: &FilenameQuery,
        limit: usize,
        files: Option<&FileSet>,
    ) -> Vec<NameHit> {
        let table = Arc::new(super::NameTable::load(conn, 1).unwrap());
        let found = table.search(query, limit, files).files;
        assert_eq!(
            found,
            reference(conn, query, limit, files),
            "table and reference differ for {:?}",
            query.text
        );
        found
    }

    fn ids(hits: &[NameHit]) -> Vec<i64> {
        hits.iter().map(|hit| hit.file.0).collect()
    }

    /// The files that these concepts find, by ID.
    fn found(conn: &Connection, concepts: &[Concept]) -> Vec<i64> {
        let mut found = ids(&searched(conn, &asked(concepts), 200, None));
        found.sort_unstable();
        found
    }

    /// Files below one root, numbered from 1 in the order of their paths. The
    /// later a file is in the list, the older it is.
    fn names_db(paths: &[&str]) -> Connection {
        let connection = seed_scored_db(&[]);
        for (id, path) in (1_i64..).zip(paths) {
            let name = path.rsplit('/').next().unwrap();
            let (title, ext) = name.rsplit_once('.').unwrap_or((name, ""));
            connection
                .execute(
                    "INSERT INTO files (id, title, rel_path, path, ext, modified)
                     VALUES (?1, ?2, ?3, ?3, ?4, ?5)",
                    rusqlite::params![id, title, path, ext, 1000 - id],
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

    fn every_word(hits: &[NameHit]) -> Vec<i64> {
        let mut held: Vec<i64> = hits
            .iter()
            .filter(|hit| hit.every_word)
            .map(|hit| hit.file.0)
            .collect();
        held.sort_unstable();
        held
    }

    // --- The rules of the reference -----------------------------------------

    /// A name of the reference: the folded pieces of a file or folder name,
    /// each with whether it begins a word.
    type Pieces = Vec<(String, bool)>;

    fn pieces_of(name: &str) -> Pieces {
        let mut found = Vec::new();
        for run in name.split(|c: char| !c.is_alphanumeric() && !super::is_combining_mark(c)) {
            for (at, piece) in seeky_core::pieces(run).enumerate() {
                found.push((crate::fold::fold_token(piece), at == 0));
            }
        }
        found
    }

    /// Whether `tokens` stand at the piece `from`: every token is a piece or
    /// pieces of one word in a row, or, for the last one, their beginning.
    /// `true` for equal.
    fn stands(name: &[(String, bool)], from: usize, tokens: &[String]) -> Vec<bool> {
        let (token, rest) = tokens.split_first().unwrap();
        let mut run = String::new();
        let mut answers = Vec::new();
        for (at, (piece, begins_word)) in name.iter().enumerate().skip(from) {
            if at > from && *begins_word {
                break;
            }
            run.push_str(piece);
            if rest.is_empty() {
                if run == *token {
                    answers.push(true);
                } else if run.starts_with(token.as_str()) {
                    answers.push(false);
                }
            } else if run == *token && at + 1 < name.len() {
                answers.extend(stands(name, at + 1, rest));
            }
        }
        answers
    }

    /// What the names of one file hold: by the word itself, by another form,
    /// and by the start.
    #[derive(Clone, Copy, Default)]
    struct Held {
        word: u64,
        other: u64,
        begins: u64,
    }

    impl Held {
        fn mask(self, by_start: u64) -> u64 {
            self.word | self.other | (self.begins & by_start)
        }
    }

    /// Add what `name` holds from its first `starts` pieces: paths, forms of
    /// several tokens, or all forms of the other concepts.
    fn holds_in(
        name: &[(String, bool)],
        starts: usize,
        concepts: &[Concept],
        wanted: impl Fn(&Concept, &[String]) -> bool,
        held: &mut Held,
    ) {
        for (at, concept) in concepts.iter().enumerate().take(64) {
            for (number, form) in concept.forms.iter().enumerate() {
                let tokens: Vec<String> = form
                    .split_whitespace()
                    .map(crate::fold::fold_token)
                    .filter(|token| !token.is_empty())
                    .collect();
                if tokens.is_empty() || !wanted(concept, &tokens) {
                    continue;
                }
                let by_start = concept.start != WordStart::Never
                    && (number == 0
                        || (concept.kind.is_code() && concept.start == WordStart::Typing));
                for from in 0..starts.min(name.len()) {
                    for equal in stands(name, from, &tokens) {
                        if equal && number == 0 {
                            held.word |= 1 << at;
                        } else if equal {
                            held.other |= 1 << at;
                        } else if by_start {
                            held.begins |= 1 << at;
                        }
                    }
                }
            }
        }
    }

    struct ReferenceFile {
        id: i64,
        passage: Option<i64>,
        modified: i64,
        raw_title: String,
        ext: String,
        /// The path of its folders below the root.
        folders: String,
        /// The raw title without the extension.
        without: String,
        /// The title, with what the extension and the paths add to it.
        title: Held,
        /// The same without the extension.
        stem: Held,
        ext_held: Held,
        dir: Held,
    }

    fn is_path(concept: &Concept, _: &[String]) -> bool {
        concept.kind == ConceptKind::Path
    }

    fn is_inside(concept: &Concept, _: &[String]) -> bool {
        concept.kind != ConceptKind::Path
    }

    /// What the names of every file hold.
    fn read_names(conn: &Connection, concepts: &[Concept]) -> Vec<ReferenceFile> {
        let in_a_row = |concept: &Concept, tokens: &[String]| {
            concept.kind != ConceptKind::Path && tokens.len() > 1
        };
        let mut statement = conn.prepare(super::FILENAME_SCORED_SCAN_SQL).unwrap();
        let mut rows = statement.query([]).unwrap();
        let mut read: Vec<ReferenceFile> = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            let raw_title: String = row.get(1).unwrap();
            let rel_path: String = row.get(2).unwrap();
            let stored: String = row.get(3).unwrap();
            let mut ext = stored.trim().trim_start_matches('.').to_ascii_lowercase();
            let (folders, base) = rel_path
                .rsplit_once(['/', '\\'])
                .unwrap_or(("", rel_path.as_str()));
            if ext.is_empty() {
                ext = super::split_trailing_extension(base).1.unwrap_or_default();
            }
            let without = raw_title
                .len()
                .checked_sub(ext.len() + 1)
                .filter(|&at| {
                    !ext.is_empty()
                        && at > 0
                        && raw_title.is_char_boundary(at)
                        && raw_title[at..].eq_ignore_ascii_case(&format!(".{ext}"))
                })
                .map_or(raw_title.as_str(), |at| &raw_title[..at]);

            let mut ext_held = Held::default();
            let ext_name = pieces_of(&ext);
            holds_in(&ext_name, usize::MAX, concepts, is_inside, &mut ext_held);
            let mut dir = Held::default();
            for folder in folders.split(['/', '\\']) {
                holds_in(
                    &pieces_of(folder),
                    usize::MAX,
                    concepts,
                    is_inside,
                    &mut dir,
                );
            }
            let title_of = |title: &str| {
                let mut held = Held::default();
                holds_in(
                    &pieces_of(title),
                    usize::MAX,
                    concepts,
                    is_inside,
                    &mut held,
                );
                let mut name = pieces_of(without);
                let stem_pieces = name.len();
                name.extend(ext_name.clone());
                holds_in(&name, stem_pieces, concepts, in_a_row, &mut held);
                let mut whole = pieces_of(folders);
                let folder_pieces = whole.len();
                whole.extend(name);
                holds_in(
                    &whole,
                    folder_pieces + stem_pieces,
                    concepts,
                    is_path,
                    &mut held,
                );
                held
            };
            read.push(ReferenceFile {
                id: row.get(0).unwrap(),
                folders: folders.to_owned(),
                without: without.to_owned(),
                passage: row.get(5).unwrap(),
                modified: row.get(4).unwrap(),
                title: title_of(&raw_title),
                stem: title_of(without),
                raw_title,
                ext,
                ext_held,
                dir,
            });
        }

        read
    }

    /// The start of a word, by the words of all names.
    fn by_start_of(read: &[ReferenceFile], concepts: &[Concept]) -> u64 {
        let mut by_start = 0_u64;
        for (at, concept) in concepts.iter().enumerate() {
            let bit = 1_u64 << at;
            let has = |form: &str| {
                read.iter().any(|file| {
                    [file.title, file.ext_held, file.dir].iter().any(|held| {
                        let found = if concept.forms.first().is_some_and(|word| word == form) {
                            held.word
                        } else {
                            held.other
                        };
                        found & bit != 0
                    })
                })
            };
            if concept.by_its_start(has) {
                by_start |= bit;
            }
        }
        by_start
    }

    /// The counts of names and folders by a plain reading of each name
    /// (SPEC-0006-R75), for the files `asked` in their order.
    fn reference_counts(conn: &Connection, query: &FilenameQuery, asked: &[FileId]) -> NameCounts {
        let concepts = &query.concepts[..query.concepts.len().min(64)];
        let read = read_names(conn, concepts);
        let by_start = by_start_of(&read, concepts);
        let k = concepts.len();
        let add = |counts: &mut [u32], held: u64| {
            for (at, count) in counts.iter_mut().enumerate() {
                *count += u32::from(held & (1 << at) != 0);
            }
        };
        let mut counts = NameCounts {
            files: read.len() as u64,
            with: vec![0; k],
            words: vec![0; asked.len()],
            in_names: vec![0; asked.len() * k],
            in_folders: vec![0; asked.len() * k],
            files_with_text: read.iter().filter(|file| file.passage.is_some()).count() as u64,
            ..NameCounts::default()
        };
        let mut all_words = 0;
        for file in &read {
            let mut name = pieces_of(&file.without);
            let stem = name.len();
            let ext = pieces_of(&file.ext);
            name.extend(ext.clone());
            let (mut words, mut in_name, mut in_folder) = (0, vec![0; k], vec![0; k]);
            for from in (0..stem).filter(|&from| name[from].1) {
                words += 1;
                let next = (from + 1..stem).find(|&at| name[at].1).unwrap_or(stem);
                let mut held = Held::default();
                holds_in(&name[from..], next - from, concepts, is_inside, &mut held);
                add(&mut in_name, held.mask(by_start));
            }
            let mut whole = pieces_of(&file.folders);
            let folders = whole.len();
            whole.extend(name);
            let mut held = Held::default();
            holds_in(&whole, folders + stem, concepts, is_path, &mut held);
            add(&mut in_name, held.mask(by_start));
            // The extension is a word when a form is all of it.
            let mut as_word = 0_u64;
            for (at, concept) in concepts.iter().enumerate() {
                let is_it = concept.kind != ConceptKind::Path
                    && concept.forms.iter().any(|form| {
                        let tokens: Vec<String> = form
                            .split_whitespace()
                            .map(crate::fold::fold_token)
                            .collect();
                        tokens.concat() == file.ext
                            && !file.ext.is_empty()
                            && stands(&ext, 0, &tokens).contains(&true)
                    });
                as_word |= u64::from(is_it) << at;
            }
            add(&mut in_name, as_word);
            for folder in file.folders.split(['/', '\\']) {
                let mut held = Held::default();
                holds_in(
                    &pieces_of(folder),
                    usize::MAX,
                    concepts,
                    is_inside,
                    &mut held,
                );
                add(&mut in_folder, held.mask(by_start));
            }
            all_words += words;
            for (at, with) in counts.with.iter_mut().enumerate() {
                *with += u64::from(in_name[at] + in_folder[at] > 0);
            }
            for (at, _) in asked.iter().enumerate().filter(|(_, id)| id.0 == file.id) {
                counts.words[at] = words;
                counts.in_names[at * k..(at + 1) * k].copy_from_slice(&in_name);
                counts.in_folders[at * k..(at + 1) * k].copy_from_slice(&in_folder);
            }
        }
        if !read.is_empty() {
            counts.average_words = f64::from(all_words) / read.len() as f64;
        }
        counts
    }

    /// The reference of the table of names: the rules of the scored mode over
    /// the raw names, with none of the shortcuts of the table.
    fn reference(
        conn: &Connection,
        query: &FilenameQuery,
        limit: usize,
        files: Option<&FileSet>,
    ) -> Vec<NameHit> {
        let concepts = &query.concepts[..query.concepts.len().min(64)];
        if limit == 0 || files.is_some_and(FileSet::is_empty) || concepts.is_empty() {
            return Vec::new();
        }
        let mut read = read_names(conn, concepts);
        let by_start = by_start_of(&read, concepts);
        read.retain(|file| files.is_none_or(|set| set.contains(FileId(file.id))));
        let title_mask =
            |file: &ReferenceFile| file.title.mask(by_start) | file.ext_held.mask(by_start);
        let dir_mask = |file: &ReferenceFile| file.dir.mask(by_start);
        let documents = read.len() as f64;
        let idf: Vec<f64> = (0..concepts.len())
            .map(|at| {
                let holding = read
                    .iter()
                    .filter(|file| (title_mask(file) | dir_mask(file)) & (1 << at) != 0)
                    .count() as f64;
                ((documents + 1.0) / (holding + 1.0)).ln() + 1.0
            })
            .collect();
        let total: f64 = idf.iter().sum();
        let all = u64::MAX >> (64 - concepts.len());
        let (stem, query_ext) = super::split_trailing_extension(query.text.trim());
        let stem = crate::fold::fold_token(stem);
        let stem = stem.rsplit(['/', '\\']).next().unwrap().trim();

        let mut scored: Vec<(f32, &ReferenceFile)> = read
            .iter()
            .filter(|file| title_mask(file) | dir_mask(file) != 0)
            .map(|file| {
                let title = crate::fold::fold_token(&file.raw_title);
                let title_stem = super::strip_folded_extension(
                    title.trim(),
                    query_ext.as_deref().unwrap_or(&file.ext),
                );
                let score = super::compute_scored_filename_score(
                    title_mask(file),
                    dir_mask(file),
                    super::stem_tokens_equal(title_stem, stem),
                    query_ext.as_deref() == Some(file.ext.as_str()) && !file.ext.is_empty(),
                    &idf,
                    total,
                    query_ext.is_some(),
                );
                (score, file)
            })
            .collect();
        scored.sort_by(|left, right| {
            right
                .0
                .total_cmp(&left.0)
                .then_with(|| right.1.modified.cmp(&left.1.modified))
                .then_with(|| left.1.raw_title.cmp(&right.1.raw_title))
                .then_with(|| left.1.id.cmp(&right.1.id))
        });
        scored.truncate(limit.clamp(1, 200));
        scored
            .into_iter()
            .map(|(score, file)| {
                let stem = file.stem.mask(by_start);
                let file_id = FileId(file.id);
                NameHit {
                    file: file_id,
                    unit: super::name_unit(file_id, file.passage),
                    score,
                    every_word: stem != 0
                        && stem | file.ext_held.mask(by_start) | dir_mask(file) == all,
                }
            })
            .collect()
    }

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
                    // Every third name is glued, so that it has pieces.
                    let title = if id % 3 == 0 {
                        format!("RelatorioAnual_NotaFiscal{id}")
                    } else {
                        format!("Relatório anual de prestação de contas {id}")
                    };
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
            let table = Arc::new(super::NameTable::load(&connection, 1).unwrap());
            let entries = table.entries.len();
            let bytes = entries * std::mem::size_of::<super::FoldedFileEntry>()
                + table.titles.bytes()
                + table.raw_titles.bytes()
                + table.dirs.bytes()
                + table.title_places.bytes()
                + table.dir_places.bytes();
            println!(
                "{files} files: {entries} entries, {bytes} bytes, p50 {:.1} ms, max {:.1} ms",
                samples[samples.len() / 2],
                samples[samples.len() - 1]
            );
            // The scored search of the same table (S1: p95 at most 30 ms).
            // With the other forms, as the analyzer gives them; the last one
            // is a path, which is asked of every file.
            let mut queries: Vec<FilenameQuery> = [
                "relatorio anual",
                "prestação de contas 31",
                "nota fiscal",
                "relatorio anual de prestacao de contas da nota fiscal 2024",
                "relat",
                "zzqx nonexistent",
            ]
            .map(typed)
            .into();
            for concept in queries.iter_mut().flat_map(|query| &mut query.concepts) {
                concept
                    .forms
                    .extend(seeky_core::other_numbers(&concept.word));
            }
            queries.push(asked(&[concept(
                &["pasta 1 2 relatorio pdf"],
                ConceptKind::Path,
                WordStart::Never,
            )]));
            // Without a filter, and with one that leaves every second file.
            // Then the counts of 240 files spread over the table
            // (SPEC-0006-R75).
            let half = FileSet::new((1..=files).step_by(2).map(FileId).collect());
            let counted: Vec<FileId> = (0..240).map(|at| FileId(1 + at * (files / 240))).collect();
            for query in &queries {
                for (label, filter) in [("", None), (" in half", Some(&half))] {
                    let mut samples: Vec<f64> = (0..200)
                        .map(|_| {
                            let started = std::time::Instant::now();
                            std::hint::black_box(table.search(query, 40, filter));
                            started.elapsed().as_secs_f64() * 1_000.0
                        })
                        .collect();
                    samples.sort_by(f64::total_cmp);
                    println!(
                        "  search {:?}{label}: p50 {:.2} ms, p95 {:.2} ms",
                        query.text, samples[100], samples[189]
                    );
                }
                let evidence = table.search(query, 40, None).evidence.unwrap();
                let mut samples: Vec<f64> = (0..200)
                    .map(|_| {
                        let started = std::time::Instant::now();
                        std::hint::black_box(evidence.counts(&counted).unwrap());
                        started.elapsed().as_secs_f64() * 1_000.0
                    })
                    .collect();
                samples.sort_by(f64::total_cmp);
                println!(
                    "  counts of {} files: p50 {:.3} ms, p95 {:.3} ms",
                    counted.len(),
                    samples[100],
                    samples[189]
                );
            }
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
        let chain: Vec<String> = typed.split('/').map(crate::fold::fold_token).collect();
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
    fn files_with_every_word(
        conn: &Connection,
        table: &Arc<super::NameTable>,
        query: &str,
    ) -> Vec<i64> {
        let hits = table.search(&typed(query), 10, None).files;
        assert_eq!(
            hits,
            reference(conn, &typed(query), 10, None),
            "table and reference differ for {query:?}"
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
        let table = Arc::new(super::NameTable::load(&conn, 1).unwrap());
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
        let table = Arc::new(super::NameTable::load(&conn, 1).unwrap());
        assert_eq!(
            table.search(&typed("ferias praia"), 10, None).files.len(),
            3
        );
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
        let hits = searched(&conn, &typed("relatorio manutencao predial"), 10, None);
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
        let hits = searched(&conn, &typed("31"), 10, None);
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
        let hits = searched(
            &conn,
            &typed("go package main func extraction_pipeline_helper_2_002Sum"),
            10,
            None,
        );
        assert_eq!(hits.first().map(|hit| hit.file.0), Some(1));
        assert!(
            hits[0].score > hits[1].score,
            "the digit must break the tie"
        );

        // The digit alone matches only the equal whole token: not `12`, not `20`.
        let digit_only = searched(&conn, &typed("2"), 10, None);
        let ids: Vec<i64> = digit_only.into_iter().map(|hit| hit.file.0).collect();
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn filename_scorer_keeps_single_letter_terms() {
        // SPEC-0006-R57, SPEC-0010-R80 (ADR-0109): a character that stands
        // alone counts, as a whole word only.
        let conn = names_db(&["vitamina d.txt", "vitamina c.txt", "carta.txt", "a e o.txt"]);
        let hits = searched(&conn, &typed("vitamina c"), 10, None);
        assert_eq!(ids(&hits), [2, 1]);
        assert_eq!(every_word(&hits), [2]);
        assert_eq!(found(&conn, &typed("c").concepts), [2]);
        // Function words alone are all the query has, so they stay.
        assert_eq!(found(&conn, &typed("a e o").concepts), [4]);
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
            let hits = searched(&conn, &typed(forbidden), 10, None);
            assert!(
                hits.is_empty(),
                "root/user component {forbidden:?} must not match"
            );
        }
        let dir_hits = searched(&conn, &typed("finance"), 10, None);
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
            let hits = searched(&conn, &typed(query), 10, None);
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
        let hits = searched(&conn, &typed("report"), 10, None);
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
        assert_eq!(searched(&conn, &typed("契約書"), 10, None)[0].file.0, 1);
        assert_eq!(searched(&conn, &typed("ДОКУМЕНТ"), 10, None)[0].file.0, 2);
        // Greek tonos stays unfolded: `αριθμός` matches `αριθμός` and does not
        // spuriously fold to `αριθμος`.
        assert_eq!(searched(&conn, &typed("αριθμός"), 10, None)[0].file.0, 3);
        assert!(searched(&conn, &typed("αριθμος"), 10, None).is_empty());
        assert_eq!(searched(&conn, &typed("تقرير"), 10, None)[0].file.0, 4);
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
            let hits = searched(&conn, &typed(query), 40, None);
            for score in hits.iter().map(|hit| hit.score) {
                assert!(score.is_finite() && score > 0.0 && score <= 1.0);
            }
        }
        assert!(searched(&conn, &typed("report"), 0, None).is_empty());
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
        crate::db::copy_groups(conn, &table, &typed(query), units, allowed.as_ref()).unwrap()
    }

    fn files(ids: &[i64]) -> Vec<FileId> {
        ids.iter().map(|&id| FileId(id)).collect()
    }

    #[test]
    fn the_table_of_names_answers_for_words_folders_and_copies() {
        // SPEC-0006-R72, SPEC-0010-R76: which files have one identity, and in
        // which order (name, date, path below the root, full path).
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
            .copies_of(&typed(""), &every, None)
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
        // path; then the lower full path (`C:/r1` for file 2, although file 5
        // has the lower document ID).
        let by_name = ask(&conn, "final", &[passage(10)], None);
        assert_eq!(
            by_name,
            [CopyGroup {
                units: vec![(passage(10), Some(passage(40)))],
                joined: 1,
                others: 4,
                named: files(&[2, 5, 3, 1]),
            }]
        );
        let by_date = ask(&conn, "nothing", &[passage(10), passage(51)], None);
        assert_eq!(
            by_date,
            [CopyGroup {
                units: vec![
                    (passage(10), Some(passage(20))),
                    (passage(51), Some(passage(21))),
                ],
                joined: 2,
                others: 4,
                named: files(&[5, 3, 1, 4]),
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
        for query in ["relatorio prestacao contas", "zzz"].map(typed) {
            let mut samples: Vec<f64> = (0..15)
                .map(|_| {
                    let started = std::time::Instant::now();
                    let groups =
                        crate::db::copy_groups(&snapshot, &table, &query, &units, None).unwrap();
                    let elapsed = started.elapsed().as_secs_f64() * 1_000.0;
                    assert_eq!(std::hint::black_box(groups).len(), 440);
                    elapsed
                })
                .collect();
            samples.sort_by(f64::total_cmp);
            println!(
                "{:?}: p50 {:.1} ms, max {:.1} ms",
                query.text,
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
        let table = Arc::new(super::NameTable::load(&conn, 42).unwrap());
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
            let query = typed(query);
            let direct = reference(&conn, &query, 40, None);
            let cached = table.search(&query, 40, None).files;
            assert_eq!(cached, direct, "unfiltered mismatch for {:?}", query.text);

            let direct_sub = reference(&conn, &query, 40, Some(&subset));
            let cached_sub = table.search(&query, 40, Some(&subset)).files;
            assert_eq!(
                cached_sub, direct_sub,
                "filtered mismatch for {:?}",
                query.text
            );
        }
    }

    // --- The counts of names and folders -------------------------------------

    /// The counts of the files `asked`, after a search by these concepts.
    fn counts_of(
        table: super::NameTable,
        concepts: &[Concept],
        files: Option<&FileSet>,
        asked_files: &[i64],
    ) -> NameCounts {
        let answer = Arc::new(table).search(&asked(concepts), 1, files);
        let ids: Vec<FileId> = asked_files.iter().map(|&id| FileId(id)).collect();
        answer
            .evidence
            .expect("the table of names keeps what it read")
            .counts(&ids)
            .expect("counts")
    }

    /// The words and, for one concept, the words that have it, of the file
    /// with this path.
    fn in_name(path: &str, concept: &Concept) -> (u32, u32) {
        let table = super::NameTable::load(&names_db(&[path]), 1).unwrap();
        let counts = counts_of(table, std::slice::from_ref(concept), None, &[1]);
        // The one file that has it is counted when its name does.
        assert_eq!(counts.with, [u64::from(counts.in_names[0] > 0)], "{path}");
        assert_eq!(counts.in_folders, [0], "{path}");
        (counts.words[0], counts.in_names[0])
    }

    #[test]
    fn a_name_gives_its_counts_per_word() {
        // SPEC-0006-R75.
        // A repeated word, and a singular with its plural.
        assert_eq!(in_name("nota e nota.txt", &word(&["nota"])), (3, 2));
        let contract = word(&["contrato", "contratos"]);
        assert_eq!(in_name("contrato e contratos.txt", &contract), (3, 2));
        // Several pieces of one word count once.
        let note = word(&["nota", "fiscal", "notafiscal", "nota fiscal"]);
        assert_eq!(in_name("NotaFiscal 2024.txt", &note), (2, 1));
        // Several tokens in a row count once for the row.
        let row = word(&["nota fiscal"]);
        assert_eq!(in_name("nota fiscal.txt", &row), (2, 1));
        assert_eq!(in_name("nota fiscal nota fiscal.txt", &row), (4, 2));
        // A code in every spelling.
        let code = concept(&["xt 6578", "xt6578"], ConceptKind::Code, WordStart::Never);
        for (path, words) in [
            ("XT-6578.txt", 2),
            ("xt6578.txt", 1),
            ("XT_6578.txt", 2),
            ("laudo XT 6578.txt", 3),
        ] {
            assert_eq!(in_name(path, &code), (words, 1), "{path}");
        }
        assert_eq!(in_name("XT-6578 xt6578.txt", &code), (3, 2));
        // A path counts once, in the name.
        let path = concept(
            &["docs plans relatorio pdf"],
            ConceptKind::Path,
            WordStart::Never,
        );
        assert_eq!(in_name("docs/plans/relatorio.pdf", &path), (1, 1));
        // The extension is one more word that has it, never one more word of
        // the name. Only all of it counts, and never its start.
        let pdf = word(&["pdf"]);
        assert_eq!(in_name("contrato.pdf", &pdf), (1, 1));
        assert_eq!(in_name("pdf do pdf.pdf", &pdf), (3, 3));
        assert_eq!(in_name("contrato.pdf", &word(&["pd"])), (1, 0));
        assert_eq!(in_name("video.mp4", &word(&["mp"])), (1, 0));
        assert_eq!(in_name("video.mp4", &word(&["mp4", "mp 4"])), (1, 1));
        // A title can end in its extension, which is then no word of the name.
        assert_eq!(in_name("laudo.pdf.pdf", &word(&["pd"])), (1, 0));
        // The end of a word that is searched by its start.
        let typing = concept(&["relat"], ConceptKind::Word, WordStart::Typing);
        assert_eq!(in_name("relatorio relatos.txt", &typing), (2, 2));
        let never = concept(&["relat"], ConceptKind::Word, WordStart::Never);
        assert_eq!(in_name("relatorio.txt", &never), (1, 0));

        // The rows are by file and concept, in the order asked. `with` and the
        // average are those of the table, whatever the filter.
        let paths = ["nota.pdf", "outro arquivo de nota.txt", "nada.txt"];
        let concepts = [word(&["nota"]), word(&["pdf"])];
        let only = FileSet::new(vec![FileId(3)]);
        for filter in [None, Some(&only)] {
            let table = super::NameTable::load(&names_db(&paths), 1).unwrap();
            let counts = counts_of(table, &concepts, filter, &[2, 9, 1]);
            assert_eq!(counts.files, 3);
            assert_eq!(counts.average_words, 2.0);
            assert_eq!(counts.with, [2, 1]);
            assert_eq!(counts.words, [4, 0, 1]);
            assert_eq!(counts.in_names, [1, 0, 0, 0, 1, 1]);
            assert_eq!(counts.in_folders, [0; 6]);
        }
        let empty = super::NameTable::load(&names_db(&[]), 1).unwrap();
        let counts = counts_of(empty, &concepts, None, &[1]);
        assert_eq!((counts.files, counts.average_words), (0, 0.0));
        assert_eq!(counts.words, [0]);
    }

    #[test]
    fn a_folder_counts_once_for_each_word() {
        // SPEC-0006-R75.
        let table = table_below(
            &["C:/nota"],
            &[
                (1, 0, "nota nota/x.txt"),
                (2, 0, "nota/antigas da nota/x.txt"),
                // The registered folder does not count.
                (3, 0, "outros/x.txt"),
                (4, 0, "NotaFiscal/x.txt"),
                // A row stands in one folder.
                (5, 0, "nota/fiscal/x.txt"),
            ],
        );
        let concepts = [word(&["nota", "notafiscal"]), word(&["nota fiscal"])];
        let counts = counts_of(table, &concepts, None, &[1, 2, 3, 4, 5]);
        assert_eq!(counts.in_folders, [1, 0, 2, 0, 0, 0, 1, 1, 1, 0]);
        assert_eq!(counts.in_names, [0; 10]);
        assert_eq!(counts.words, [1; 5]);
        assert_eq!(counts.with, [4, 1]);
    }

    // --- The rules of ADR-0109 -----------------------------------------------

    #[test]
    fn an_extension_word_is_evidence_for_files_of_that_type() {
        // SPEC-0010-R78.
        let conn = names_db(&["contrato.docx", "contrato.pdf", "planta.pdf", "video.mp4"]);
        let hits = searched(&conn, &typed("contrato pdf"), 10, None);
        assert_eq!(ids(&hits), [2, 1, 3]);
        assert_eq!(every_word(&hits), [2]);
        // The extension alone does not make a name hold every word, also not
        // when it is asked as pieces in a row.
        let mp4 = word(&["mp4", "mp 4"]);
        let hits = searched(&conn, &asked(&[mp4]), 10, None);
        assert_eq!(ids(&hits), [4]);
        assert!(every_word(&hits).is_empty());
    }

    #[test]
    fn singular_and_plural_find_each_other_in_names() {
        // SPEC-0010-R79.
        let conn = names_db(&[
            "contratos 2024.txt",
            "contrato.txt",
            "contratado.txt",
            "Animais/foto.txt",
            "reuniões.txt",
        ]);
        let contract = |forms: &[&str]| found(&conn, &[word(forms)]);
        assert_eq!(contract(&["contrato", "contratos"]), [1, 2]);
        assert_eq!(contract(&["contratos", "contrato"]), [1, 2]);
        assert_eq!(contract(&["animal", "animais"]), [4]);
        assert_eq!(contract(&["reuniao", "reunioes"]), [5]);
    }

    #[test]
    fn a_glued_name_is_found_by_its_pieces_and_as_a_whole() {
        // SPEC-0010-R80.
        let conn = names_db(&[
            "NotaFiscal123.pdf",
            "ContaCorrente/extrato.txt",
            "aula10.txt",
            "notas fiscais.txt",
        ]);
        let one = |form: &str| {
            found(
                &conn,
                &[concept(&[form], ConceptKind::Word, WordStart::Never)],
            )
        };
        for form in [
            "nota",
            "fiscal",
            "123",
            "notafiscal",
            "fiscal123",
            "notafiscal123",
            "nota fiscal",
        ] {
            assert_eq!(one(form), [1], "{form}");
        }
        assert_eq!(one("corrente"), [2]);
        assert_eq!(one("contacorrente"), [2]);
        assert_eq!(one("aula"), [3]);
        assert_eq!(one("10"), [3]);
        assert_eq!(one("aula10"), [3]);
        for form in ["ota", "iscal", "ula", "1"] {
            assert!(one(form).is_empty(), "{form}");
        }
        // The start of a word is the start of a piece, over the pieces too.
        assert_eq!(found(&conn, &[word(&["notafis"])]), [1]);
        assert!(found(&conn, &[word(&["otafis"])]).is_empty());

        // The exact searches read whole words.
        let table = super::NameTable::load(&conn, 1).unwrap();
        assert_eq!(files_named(&table, "notafiscal123"), [1]);
        assert_eq!(files_named(&table, "aula10"), [3]);
        assert!(files_named(&table, "nota").is_empty());
        assert!(files_named(&table, "aula").is_empty());
        assert_eq!(files_named(&table, "contacorrente"), [2]);
        assert_eq!(files_in(&table, "contacorrente"), [2]);
        assert!(files_in(&table, "conta").is_empty());

        // So does the bonus of an equal stem.
        let glued = names_db(&["NotaFiscal123 b.txt", "NotaFiscal123.txt"]);
        let query = FilenameQuery {
            text: "NotaFiscal123".to_owned(),
            ..asked(&[word(&["nota", "notafiscal123"]), word(&["fiscal"])])
        };
        let hits = searched(&glued, &query, 10, None);
        assert_eq!(ids(&hits), [2, 1]);
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn the_start_of_a_word_is_decided_by_all_names() {
        // SPEC-0010-R82: by the names of the whole index, whatever the filter.
        let ata = [word(&["ata", "atas"])];
        let only = |conn: &Connection, file: i64| {
            let filter = FileSet::new(vec![FileId(file)]);
            ids(&searched(conn, &asked(&ata), 10, Some(&filter)))
        };

        // The word and another form: whole words only.
        let both = names_db(&["atacado.txt", "ata.txt", "atas.txt"]);
        assert_eq!(found(&both, &ata), [2, 3]);
        assert!(only(&both, 1).is_empty());
        // The other form in a folder name or an extension counts too.
        let folder = names_db(&["atacado.txt", "ata.txt", "atas/x.txt"]);
        assert_eq!(found(&folder, &ata), [2, 3]);
        assert!(only(&folder, 1).is_empty());
        let ext = names_db(&["atacado.txt", "ata.txt", "x.atas"]);
        assert_eq!(found(&ext, &ata), [2, 3]);

        // No other form, or not the word: the start is searched.
        let alone = names_db(&["atacado.txt", "ata.txt"]);
        assert_eq!(found(&alone, &ata), [1, 2]);
        assert_eq!(only(&alone, 1), [1]);
        let plural = names_db(&["atacado.txt", "atas.txt"]);
        assert_eq!(found(&plural, &ata), [1, 2]);
        let neither = names_db(&["atacado.txt", "data.txt"]);
        assert_eq!(found(&neither, &ata), [1]);
        assert_eq!(only(&neither, 1), [1]);
    }

    #[test]
    fn the_word_being_typed_is_searched_by_its_start_in_names() {
        // SPEC-0010-R82 (a).
        let conn = names_db(&[
            "animal.txt",
            "animais.txt",
            "animalia.txt",
            "animaisinhos.txt",
        ]);
        let forms = ["animal", "animais"];
        assert_eq!(found(&conn, &[word(&forms)]), [1, 2]);
        // Only the word itself, never another form of it.
        let typing = concept(&forms, ConceptKind::Word, WordStart::Typing);
        assert_eq!(found(&conn, &[typing]), [1, 2, 3]);
        let never = concept(&["anim"], ConceptKind::Word, WordStart::Never);
        assert!(found(&conn, &[never]).is_empty());
    }

    #[test]
    fn a_code_in_a_name_is_found_in_every_spelling() {
        // SPEC-0010-R83.
        let conn = names_db(&[
            "XT-6578.pdf",
            "xt6578.pdf",
            "laudo XT 6578.pdf",
            "XT_6578.pdf",
            "XT-65789.pdf",
            "XT-657.pdf",
            "xt/6578.pdf",
            "XT6578b.pdf",
        ]);
        let code =
            |forms: &[&str], start| found(&conn, &[concept(forms, ConceptKind::Code, start)]);
        // As `XT-6578` and as `xt6578` are read.
        assert_eq!(
            code(&["xt 6578", "xt6578"], WordStart::Never),
            [1, 2, 3, 4, 8]
        );
        assert_eq!(
            code(&["xt6578", "xt 6578"], WordStart::Never),
            [1, 2, 3, 4, 8]
        );
        // While it is typed, the last token of every form is a start.
        assert_eq!(
            code(&["xt 657", "xt657"], WordStart::Typing),
            [1, 2, 3, 4, 5, 6, 8]
        );
        // The file type at the end of the name is part of the name.
        assert_eq!(code(&["6578 pdf"], WordStart::Never), [1, 2, 3, 4, 7]);
    }

    #[test]
    fn a_path_is_matched_over_folders() {
        // SPEC-0010-R83.
        let conn = names_db(&[
            "x/docs/plans/relatorio.pdf",
            "docs/other/relatorio.pdf",
            "docs/plans/relatorio.docx",
            "plans/docs relatorio.pdf",
        ]);
        let path = |form: &str, start| concept(&[form], ConceptKind::Path, start);
        let whole = path("docs plans relatorio pdf", WordStart::Never);
        let hits = searched(&conn, &asked(std::slice::from_ref(&whole)), 10, None);
        assert_eq!(ids(&hits), [1]);
        // It counts as a match in the name.
        assert_eq!(every_word(&hits), [1]);
        assert_eq!(
            found(&conn, &[path("plans relatorio doc", WordStart::Typing)]),
            [3]
        );
        assert!(found(&conn, &[path("plans relatorio doc", WordStart::Never)]).is_empty());
        // A form of another kind stands in one name.
        let code = concept(&["docs plans"], ConceptKind::Code, WordStart::Never);
        assert!(found(&conn, &[code]).is_empty());
    }

    #[test]
    fn function_words_count_for_nothing_in_names() {
        // SPEC-0010-R81: they are no concept, and the text is not matched.
        let conn = names_db(&["de.txt", "relatorio anual.txt"]);
        let query = FilenameQuery {
            text: "o relatorio de anual".to_owned(),
            ..asked(&[word(&["relatorio"]), word(&["anual"])])
        };
        let hits = searched(&conn, &query, 10, None);
        assert_eq!(ids(&hits), [2]);
        assert_eq!(every_word(&hits), [2]);
    }

    #[test]
    fn quotes_stay_exact_in_names() {
        // SPEC-0010-R78: a quoted word has no other form and no start.
        let conn = names_db(&["contrato.txt", "contratos.txt", "contratado.txt"]);
        let quoted = concept(&["contrato"], ConceptKind::Word, WordStart::Never);
        assert_eq!(found(&conn, &[quoted]), [1]);
    }

    #[test]
    fn a_letter_that_the_analyzer_writes_out_still_finds_its_name() {
        // SPEC-0006-R45: the analyzer writes `ß` out, and the fold of the
        // names does too.
        let conn = names_db(&["Straße.txt", "strasse.txt"]);
        let typed = Concept {
            word: "Straße".to_owned(),
            ..word(&["strasse"])
        };
        assert_eq!(found(&conn, &[typed]), [1, 2]);
    }

    #[test]
    fn only_the_best_files_are_kept_while_they_are_scored() {
        // SPEC-0006-R57: better files come after worse ones, so the files that
        // are kept change while the table is read.
        let paths: Vec<String> = (0..60)
            .map(|number| match (number * 7) % 4 {
                0 => format!("fiscal/{number}.txt"),
                1 => format!("nota {number}.txt"),
                2 => format!("fiscal/nota {number}.txt"),
                _ => format!("nota fiscal {number}.txt"),
            })
            .collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let conn = names_db(&paths);
        for limit in 1..=20 {
            let hits = searched(&conn, &typed("nota fiscal"), limit, None);
            assert_eq!(hits.len(), limit);
        }
    }

    /// Words from which the random names and forms are made: pieces of one
    /// letter, pieces that a mark parts, and letters of several bytes.
    const PARTS: [&str; 20] = [
        "x",
        "C",
        "eSocial",
        "αβ",
        "Straße",
        "中",
        "Nota",
        "fiscal",
        "ata",
        "atas",
        "atacado",
        "a",
        "c",
        "1º",
        "10",
        "mp",
        "4",
        "Relatório",
        "XT",
        "de",
    ];

    fn random_name() -> impl Strategy<Value = String> {
        let part = (
            proptest::sample::select(&PARTS[..]),
            proptest::sample::select(&["", "", " ", "-", "_", "."][..]),
        );
        proptest::collection::vec(part, 1..4).prop_map(|parts| {
            let mut name = String::new();
            for (part, sign) in parts {
                name.push_str(part);
                name.push_str(sign);
            }
            name
        })
    }

    fn random_concept() -> impl Strategy<Value = Concept> {
        let token = || {
            (proptest::sample::select(&PARTS[..]), 1_usize..12).prop_map(|(part, length)| {
                crate::fold::fold_token(part)
                    .chars()
                    .take(length)
                    .collect::<String>()
            })
        };
        let form = proptest::collection::vec(token(), 1..3).prop_map(|tokens| tokens.join(" "));
        let glued = (token(), token()).prop_map(|(left, right)| format!("{left}{right}"));
        (
            proptest::collection::vec(prop_oneof![4 => form, 1 => glued], 1..4),
            proptest::sample::select(
                &[
                    ConceptKind::Word,
                    ConceptKind::Word,
                    ConceptKind::Code,
                    ConceptKind::Path,
                ][..],
            ),
            proptest::sample::select(
                &[WordStart::Never, WordStart::WhenAlone, WordStart::Typing][..],
            ),
        )
            .prop_map(|(mut forms, kind, start)| {
                let mut seen = std::collections::HashSet::new();
                forms.retain(|form| seen.insert(form.clone()));
                Concept {
                    word: forms[0].clone(),
                    forms,
                    kind,
                    start,
                }
            })
    }

    /// Folders, title, extension, and whether the title ends in it.
    type RandomFile = (Vec<String>, String, &'static str, bool);

    fn random_files() -> impl Strategy<Value = Vec<RandomFile>> {
        proptest::collection::vec(
            (
                proptest::collection::vec(random_name(), 0..3),
                random_name(),
                proptest::sample::select(&["", "txt", "pdf", "mp4", "7z"][..]),
                proptest::bool::ANY,
            ),
            1..8,
        )
    }

    fn files_db(names: &[RandomFile]) -> Connection {
        let conn = seed_scored_db(&[]);
        for (id, (folders, title, ext, extension_in_title)) in (1_i64..).zip(names) {
            let folders: String = folders.iter().map(|folder| format!("{folder}/")).collect();
            let file = if ext.is_empty() {
                title.clone()
            } else {
                format!("{title}.{ext}")
            };
            let rel_path = format!("{folders}{file}");
            let stored = if *extension_in_title { &file } else { title };
            conn.execute(
                "INSERT INTO files (id, title, rel_path, path, ext, modified)
                 VALUES (?1, ?2, ?3, ?3 || ?1, ?4, ?5)",
                rusqlite::params![id, stored, rel_path, ext, id % 3],
            )
            .unwrap();
        }
        conn
    }

    /// The files that `keep` leaves.
    fn kept(keep: Option<Vec<bool>>) -> Option<FileSet> {
        keep.map(|keep| {
            FileSet::new(
                (1_i64..)
                    .zip(keep)
                    .filter(|(_, keep)| *keep)
                    .map(|(id, _)| FileId(id))
                    .collect(),
            )
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]

        #[test]
        fn the_table_of_names_gives_what_the_reference_gives(
            names in random_files(),
            concepts in proptest::collection::vec(random_concept(), 1..4),
            suffix in proptest::sample::select(&["", "", ".pdf", ".mp4"][..]),
            keep in proptest::option::of(proptest::collection::vec(proptest::bool::ANY, 8)),
            limit in 1_usize..6,
        ) {
            // SPEC-0006-R57, SPEC-0006-R72: no shortcut of the table changes an answer.
            let conn = files_db(&names);
            let mut query = asked(&concepts);
            query.text.push_str(suffix);
            let filter = kept(keep);
            let table = Arc::new(super::NameTable::load(&conn, 1).unwrap());
            prop_assert_eq!(
                table.search(&query, limit, filter.as_ref()).files,
                reference(&conn, &query, limit, filter.as_ref()),
                "{:?}",
                concepts.iter().map(|one| (&one.forms, one.kind, one.start)).collect::<Vec<_>>()
            );
        }

        #[test]
        fn the_counts_of_names_equal_a_plain_reading(
            names in random_files(),
            mut concepts in proptest::collection::vec(random_concept(), 1..4),
            // A word that an extension can be.
            ext_word in proptest::option::of(
                proptest::sample::select(&["pdf", "pd", "mp4", "7z", "txt"][..]),
            ),
            keep in proptest::option::of(proptest::collection::vec(proptest::bool::ANY, 8)),
        ) {
            // SPEC-0006-R75.
            concepts.extend(ext_word.map(|ext| word(&[ext])));
            let conn = files_db(&names);
            let query = asked(&concepts);
            // Also a file that the table does not have.
            let asked_files: Vec<FileId> = (1..=names.len() as i64).rev().chain([99]).map(FileId).collect();
            let table = Arc::new(super::NameTable::load(&conn, 1).unwrap());
            let filter = kept(keep).filter(|files| !files.is_empty());
            let counts = table
                .search(&query, 1, filter.as_ref())
                .evidence
                .expect("evidence")
                .counts(&asked_files)
                .expect("counts");
            let plain = reference_counts(&conn, &query, &asked_files);
            let parts = |counts: &NameCounts| {
                (
                    (counts.files, counts.average_words.to_bits()),
                    counts.with.clone(),
                    counts.words.clone(),
                    counts.in_names.clone(),
                    counts.in_folders.clone(),
                )
            };
            prop_assert_eq!(
                parts(&counts),
                parts(&plain),
                "{:?}",
                concepts.iter().map(|one| (&one.forms, one.kind, one.start)).collect::<Vec<_>>()
            );
        }
    }
}
