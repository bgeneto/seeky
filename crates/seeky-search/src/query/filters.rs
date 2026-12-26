//! Inline metadata filters (SPEC-0010 §5.2, R17, R18).
//!
//! The scanner splits the query into words and balanced quoted spans, then
//! removes the spans that parse as a filter: `ext:`, `in:`, `after:`, `before:`,
//! `date:`, a range `D1..D2`, and the Portuguese or English relative-date
//! expressions of §5.2. A date without one of these words is text (R73).
//! Days begin at midnight of the caller's offset from UTC (R72). A relative
//! date resolves only against a caller-supplied `now`, never the wall clock
//! (R18); without one the expression stays literal text. An ambiguous numeric
//! date (`03/04/2025`) is never a filter (Q7).
//!
//! Parsing is total: [`parse`] reports a recognized prefix with an unusable
//! value as [`RankingError::InvalidQueryFilter`], and [`parse_lenient`] keeps
//! such a token as literal query text instead, which is what the pipeline uses
//! so a typo never fails a search.

use crate::RankingError;
use crate::query::classify::trim_token;
use crate::query::normalize::{fold, nfc};
use seeky_core::{
    DateLocale, FilterFragment, FilterKind, InlineFilter, QueryConfig, QueryRule, TypedFilter,
};

/// Nanoseconds in one UTC day.
pub const NS_PER_DAY: i64 = 86_400_000_000_000;

const NS_PER_MINUTE: i64 = 60_000_000_000;

/// The folders that `in:` can name (SPEC-0010-R74).
///
/// The analyzer never reads the index or the filesystem: the caller answers.
pub trait FolderNames: std::fmt::Debug {
    /// The folded names of a chain of folders, each directly inside the one
    /// before, when such a folder exists. The caller folds, so that a typed
    /// name and a stored one go through the same fold.
    fn find_folder(&self, names: &[&str]) -> Option<Vec<String>>;
}

/// Inputs of one filter pass.
#[derive(Clone, Copy, Debug)]
pub struct FilterInput<'a> {
    /// Analysis configuration of the pass.
    pub config: &'a QueryConfig,
    /// Caller-supplied UTC instant in nanoseconds; `None` leaves relative dates
    /// literal (no ambient clock).
    pub now_ns: Option<i64>,
    /// Distance of the caller from UTC in minutes, positive to the east; days,
    /// weeks, months, and years begin at midnight of this offset (R72).
    pub utc_offset_minutes: i32,
    /// Folders for `in:`; `None` knows none, so the words stay text.
    pub folders: Option<&'a dyn FolderNames>,
}

/// One scanned piece of the query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment<'a> {
    /// A whitespace-delimited word.
    Word {
        /// Original text.
        text: &'a str,
        /// Start character offset in the query.
        start: u32,
        /// End character offset in the query, exclusive.
        end: u32,
    },
    /// A balanced quoted span; `text` is the inner content.
    Quoted {
        /// Inner text, original spacing.
        text: &'a str,
        /// Start character offset of the opening quote.
        start: u32,
        /// End character offset after the closing quote.
        end: u32,
    },
}

impl<'a> Segment<'a> {
    /// The original text of the segment (inner content for a quoted span).
    #[must_use]
    pub fn text(&self) -> &'a str {
        match self {
            Self::Word { text, .. } | Self::Quoted { text, .. } => text,
        }
    }

    /// Character span of the segment in the original query.
    #[must_use]
    pub const fn span(&self) -> (u32, u32) {
        match self {
            Self::Word { start, end, .. } | Self::Quoted { start, end, .. } => (*start, *end),
        }
    }
}

/// What one filter pass produced.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParsedFilters {
    /// Query text with the recognized filter spans removed, whitespace collapsed.
    pub text: String,
    /// Query text with only the recognized filter spans removed, preserving
    /// quotes, parentheses, and unary `+`/`-` adjacency for Boolean parsing.
    pub raw_text: String,
    /// Balanced quoted phrases, NFC, original case.
    pub phrases: Vec<String>,
    /// Removed fragments, in query order.
    pub fragments: Vec<FilterFragment>,
    /// The same pieces as they are told to the caller (SPEC-0002-R77).
    pub typed: Vec<TypedFilter>,
    /// The filter the fragments built, when any predicate is active.
    pub filter: Option<InlineFilter>,
    /// Filter rules that fired, in query order (diagnostics, no text).
    pub rules: Vec<QueryRule>,
}

/// Split a query into words and balanced quoted spans.
///
/// An unbalanced quote is literal text: everything from the quote to the end of
/// the query becomes one word, so no phrase is invented.
#[must_use]
pub fn scan(query: &str) -> Vec<Segment<'_>> {
    let mut segments = Vec::new();
    let mut characters = query.char_indices().peekable();
    let mut position = 0_u32;
    let mut word: Option<(u32, usize)> = None;
    while let Some(&(byte, character)) = characters.peek() {
        if matches!(character, '"' | '“') {
            if let Some((start, start_byte)) = word.take() {
                segments.push(Segment::Word {
                    text: &query[start_byte..byte],
                    start,
                    end: position,
                });
            }
            let open = character;
            let start = position;
            characters.next();
            position += 1;
            let inner_start_byte = byte + character.len_utf8();
            let mut closed_at = None;
            while let Some(&(inner_byte, inner)) = characters.peek() {
                if closes(open, inner) {
                    closed_at = Some(inner_byte);
                    characters.next();
                    position += 1;
                    break;
                }
                characters.next();
                position += 1;
            }
            match closed_at {
                Some(inner_end_byte) => segments.push(Segment::Quoted {
                    text: &query[inner_start_byte..inner_end_byte],
                    start,
                    end: position,
                }),
                None => {
                    // Unbalanced: the opening quote and the remainder are text.
                    segments.push(Segment::Word {
                        text: &query[byte..],
                        start,
                        end: position,
                    });
                }
            }
            continue;
        }
        if character.is_whitespace() {
            if let Some((start, start_byte)) = word.take() {
                segments.push(Segment::Word {
                    text: &query[start_byte..byte],
                    start,
                    end: position,
                });
            }
            characters.next();
            position += 1;
            continue;
        }
        if word.is_none() {
            word = Some((position, byte));
        }
        characters.next();
        position += 1;
    }
    if let Some((start, start_byte)) = word {
        segments.push(Segment::Word {
            text: &query[start_byte..],
            start,
            end: position,
        });
    }
    segments
}

fn closes(open: char, candidate: char) -> bool {
    match open {
        '“' => candidate == '”' || candidate == '"',
        _ => candidate == '"',
    }
}

/// Parse the inline filters strictly.
///
/// # Errors
///
/// [`RankingError::InvalidQueryFilter`] when a recognized prefix (`ext:`, `in:`,
/// `after:`, `before:`, `date:`) or a range carries a value that cannot become a
/// filter, or when two date filters exclude each other.
pub fn parse(query: &str, input: &FilterInput<'_>) -> Result<ParsedFilters, RankingError> {
    walk(query, input, true, true)
}

/// Parse the inline filters, keeping any unusable token as literal text.
#[must_use]
pub fn parse_lenient(query: &str, input: &FilterInput<'_>) -> ParsedFilters {
    match walk(query, input, false, true) {
        Ok(parsed) => parsed,
        Err(_) => {
            // Unreachable in practice (the lenient walk keeps every failure as
            // text); fall back to analysis without filters rather than losing a
            // query. Phrases are still recognized.
            let mut config = input.config.clone();
            config.filters_enabled = false;
            let disabled = FilterInput {
                config: &config,
                ..*input
            };
            walk(query, &disabled, false, true).unwrap_or_else(|_| ParsedFilters {
                text: nfc(query),
                raw_text: nfc(query),
                ..ParsedFilters::default()
            })
        }
    }
}

impl ParsedFilters {
    /// Records one piece that is cut out of `query`: its place in characters,
    /// for [`strip_spans`], and what the caller is told of it, with its place
    /// in bytes (SPEC-0002-R77). Without a `value` the value is the piece.
    fn cut(
        &mut self,
        query: &str,
        kind: FilterKind,
        span: (u32, u32),
        value: Option<&str>,
        (after_ns, before_ns): DateBounds,
    ) {
        self.fragments.push(FilterFragment {
            kind,
            text_span: span,
        });
        let byte = |character: u32| {
            query
                .char_indices()
                .nth(character as usize)
                .map_or(query.len(), |(byte, _)| byte)
        };
        let (start, end) = (byte(span.0), byte(span.1));
        let offset = |byte: usize| u32::try_from(byte).unwrap_or(u32::MAX);
        self.typed.push(TypedFilter {
            kind,
            value: value.unwrap_or(&query[start..end]).to_string(),
            start_utf8: offset(start),
            end_utf8: offset(end),
            after_ns,
            before_ns,
        });
    }
}

/// Builder of one `InlineFilter` from the removed fragments.
#[derive(Default)]
struct Builder {
    extensions: Vec<String>,
    after: Option<i64>,
    before: Option<i64>,
    folders: Vec<Vec<String>>,
}

impl Builder {
    /// Several date filters must all hold, so the smallest range stays.
    fn narrow_modified(&mut self, after: Option<i64>, before: Option<i64>) {
        self.after = self.after.max(after);
        self.before = self.before.into_iter().chain(before).min();
    }

    fn finish(self) -> Option<InlineFilter> {
        if self.extensions.is_empty()
            && self.after.is_none()
            && self.before.is_none()
            && self.folders.is_empty()
        {
            return None;
        }
        let mut extensions = self.extensions;
        extensions.sort();
        extensions.dedup();
        Some(InlineFilter {
            extensions,
            folders: self.folders,
            modified_after_ns: self.after,
            modified_before_ns: self.before,
        })
    }
}

/// One pass over the query. Without `dates` every date word stays text.
#[allow(clippy::too_many_lines)]
fn walk(
    query: &str,
    input: &FilterInput<'_>,
    strict: bool,
    dates: bool,
) -> Result<ParsedFilters, RankingError> {
    let mut parsed = ParsedFilters::default();
    if !input.config.filters_enabled {
        let normalized = nfc(query);
        parsed.text = super::normalize::collapse_whitespace(&normalized);
        parsed.raw_text = normalized;
        return Ok(parsed);
    }
    let segments = scan(query);
    let folded: Vec<String> = segments
        .iter()
        .map(|segment| match segment {
            Segment::Word { text, .. } => fold(trim_token(text)),
            Segment::Quoted { .. } => String::new(),
        })
        .collect();
    let mut builder = Builder::default();
    let mut kept: Vec<String> = Vec::new();
    let mut index = 0;
    while index < segments.len() {
        let segment = segments[index];
        match segment {
            Segment::Quoted { text, .. } => {
                let phrase = nfc(text.trim());
                if !phrase.is_empty() {
                    parsed.phrases.push(phrase);
                    kept.push(text.trim().to_string());
                }
                index += 1;
            }
            Segment::Word { text, start, end } => {
                if let Some(value) = strip_prefix_ci(text, "ext:") {
                    match parse_extensions(value) {
                        Some(extensions) => {
                            builder.extensions.extend(extensions);
                            parsed.cut(
                                query,
                                FilterKind::Extension,
                                (start, end),
                                Some(value),
                                (None, None),
                            );
                            parsed.rules.push(QueryRule::FilterExtension);
                        }
                        None if strict => {
                            return Err(RankingError::InvalidQueryFilter {
                                kind: FilterKind::Extension,
                            });
                        }
                        None => kept.push(text.to_string()),
                    }
                    index += 1;
                    continue;
                }
                if starts_with_ci(text, "in:") {
                    // `in:"annual reports"` arrives as a word `in:` plus a quoted
                    // span; the span is the folder value, not a phrase.
                    let inline = strip_prefix_ci(text, "in:");
                    let mut consumed = 1_usize;
                    let value = match inline {
                        Some(value) if !value.is_empty() => value.to_string(),
                        _ => match segments.get(index + 1) {
                            Some(Segment::Quoted { text: quoted, .. }) => {
                                consumed = 2;
                                (*quoted).to_string()
                            }
                            Some(Segment::Word { text: word, .. }) => {
                                consumed = 2;
                                (*word).to_string()
                            }
                            None => String::new(),
                        },
                    };
                    let span_end = if consumed == 2 {
                        segments[index + 1].span().1
                    } else {
                        end
                    };
                    match resolve_folder(&value, input.folders) {
                        Some(chain) => {
                            builder.folders.push(chain);
                            parsed.cut(
                                query,
                                FilterKind::Folder,
                                (start, span_end),
                                Some(value.trim().trim_matches('"')),
                                (None, None),
                            );
                            parsed.rules.push(QueryRule::FilterFolder);
                        }
                        None if strict => {
                            return Err(RankingError::InvalidQueryFilter {
                                kind: FilterKind::Folder,
                            });
                        }
                        None => keep_literal(&mut kept, &segments, index, consumed),
                    }
                    index += consumed;
                    continue;
                }
                if dates && let Some(value) = date_word(text) {
                    match value {
                        Some((after, before)) => {
                            let offset = offset_ns(input.utc_offset_minutes);
                            let after = after.map(|local| local.saturating_sub(offset));
                            let before = before.map(|local| local.saturating_sub(offset));
                            builder.narrow_modified(after, before);
                            parsed.cut(
                                query,
                                FilterKind::Modified,
                                (start, end),
                                None,
                                (after, before),
                            );
                            parsed.rules.push(QueryRule::FilterDate);
                        }
                        None if strict => {
                            return Err(RankingError::InvalidQueryFilter {
                                kind: FilterKind::Modified,
                            });
                        }
                        None => kept.push(text.to_string()),
                    }
                    index += 1;
                    continue;
                }
                if dates
                    && let Some((relative, words, locale)) = relative_at(&segments, &folded, index)
                    && relative_date_enabled(locale, input.config)
                    && let Some(now) = input.now_ns
                {
                    let (after, before) =
                        relative.resolve(now, offset_ns(input.utc_offset_minutes));
                    builder.narrow_modified(Some(after), Some(before));
                    let span_end = segments
                        .get(index + words - 1)
                        .map_or(end, |segment| segment.span().1);
                    parsed.cut(
                        query,
                        FilterKind::Modified,
                        (start, span_end),
                        None,
                        (Some(after), Some(before)),
                    );
                    parsed.rules.push(match locale {
                        DateLocale::Pt => QueryRule::FilterRelativeDatePt,
                        DateLocale::En => QueryRule::FilterRelativeDateEn,
                    });
                    index += words;
                    continue;
                }
                kept.push(text.to_string());
                index += 1;
            }
        }
    }
    if let (Some(after), Some(before)) = (builder.after, builder.before)
        && after >= before
    {
        if strict {
            return Err(RankingError::InvalidQueryFilter {
                kind: FilterKind::Modified,
            });
        }
        // No file can hold them all. Dropping them would search for less than
        // the person typed, so every date word is read again as text.
        return walk(query, input, false, false);
    }
    parsed.filter = builder.finish();
    // Segments are whitespace-delimited, so joining with one space is already
    // the §5.2 collapse outside a phrase; a quoted phrase keeps its inner runs.
    parsed.text = kept.join(" ");
    parsed.raw_text = nfc(&strip_spans(query, &parsed.fragments));
    Ok(parsed)
}

/// Remove the character spans of recognized filter fragments from `query`,
/// preserving quotes, parentheses, and unary `+`/`-` adjacency.
fn strip_spans(query: &str, fragments: &[FilterFragment]) -> String {
    if fragments.is_empty() {
        return query.to_string();
    }
    let mut out = String::with_capacity(query.len());
    let mut frag_index = 0_usize;
    for (idx, ch) in query.chars().enumerate() {
        let char_index = idx as u32;
        while frag_index < fragments.len() && char_index >= fragments[frag_index].text_span.1 {
            frag_index += 1;
        }
        let in_fragment = frag_index < fragments.len()
            && char_index >= fragments[frag_index].text_span.0
            && char_index < fragments[frag_index].text_span.1;
        if !in_fragment {
            out.push(ch);
        }
    }
    out
}

fn starts_with_ci(text: &str, prefix: &str) -> bool {
    strip_prefix_ci(text, prefix).is_some()
}

/// Keep an unresolvable `in:` fragment as literal text, including the value
/// segment it consumed, so no part of the query is silently dropped.
fn keep_literal(kept: &mut Vec<String>, segments: &[Segment<'_>], index: usize, consumed: usize) {
    if let Some(segment) = segments.get(index) {
        kept.push(segment.text().to_string());
    }
    if consumed == 2
        && let Some(segment) = segments.get(index + 1)
    {
        kept.push(segment.text().to_string());
    }
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// Parse `ext:pdf` / `ext:pdf,docx` / `ext:.pdf` into dotless lowercase tokens.
fn parse_extensions(value: &str) -> Option<Vec<String>> {
    let mut extensions = Vec::new();
    for item in value.split(',') {
        let item = item.trim().trim_start_matches('.');
        let valid = !item.is_empty()
            && item.len() <= 24
            && item
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'_' | b'-'));
        if !valid {
            return None;
        }
        let lowered = item.to_ascii_lowercase();
        if !extensions.contains(&lowered) {
            extensions.push(lowered);
        }
    }
    if extensions.is_empty() {
        return None;
    }
    Some(extensions)
}

/// The chain of folder names of an `in:` value, when such a folder exists.
///
/// `/` and `\` part the names. `.`, `..`, and an empty part are not names.
fn resolve_folder(value: &str, folders: Option<&dyn FolderNames>) -> Option<Vec<String>> {
    let normalized = value.trim().trim_matches('"').replace('\\', "/");
    let names: Vec<&str> = normalized.trim().trim_matches('/').split('/').collect();
    if names.iter().any(|name| matches!(*name, "" | "." | "..")) {
        return None;
    }
    folders?.find_folder(&names)
}

/// An inclusive lower and an exclusive upper bound in nanoseconds, in the
/// calendar of the caller; `None` leaves a side open.
type DateBounds = (Option<i64>, Option<i64>);

/// What a word that filters by a written date holds (R73): `after:D`,
/// `before:D`, `date:D`, `date:D1..D2`, or `D1..D2` alone. `None` for any other
/// word, `Some(None)` when the value cannot be read.
fn date_word(word: &str) -> Option<Option<DateBounds>> {
    let closed = |(after, before): (i64, i64)| (Some(after), Some(before));
    if let Some(value) = strip_prefix_ci(word, "after:") {
        return Some(period(trim_token(value)).map(|(start, _)| (Some(start), None)));
    }
    if let Some(value) = strip_prefix_ci(word, "before:") {
        return Some(period(trim_token(value)).map(|(start, _)| (None, Some(start))));
    }
    if let Some(value) = strip_prefix_ci(word, "date:") {
        let value = trim_token(value);
        let (first, last) = value.split_once("..").unwrap_or((value, value));
        return Some(range(first, last).map(closed));
    }
    // Alone, only days and months make a range: `2020..2024` can be anything.
    let (first, last) = trim_token(word).split_once("..")?;
    let day_or_month = |end| matches!(date_fields(end), Some((_, Some(_), _)));
    (day_or_month(first) && day_or_month(last)).then(|| range(first, last).map(closed))
}

/// From the start of `first` to the end of `last`; `None` when it ends before it
/// starts.
fn range(first: &str, last: &str) -> Option<(i64, i64)> {
    let (start, _) = period(first)?;
    let (_, end) = period(last)?;
    (start < end).then_some((start, end))
}

/// The start of a day, month, or year and the start of the next one; `None` when
/// the calendar has no such date.
fn period(token: &str) -> Option<(i64, i64)> {
    let (first, next) = match date_fields(token)? {
        (year, None, _) => (days_from_civil(year, 1, 1), days_from_civil(year + 1, 1, 1)),
        (year, Some(month), day) => {
            if !(1..=12).contains(&month) {
                return None;
            }
            match day {
                None => {
                    let (next_year, next_month) = shift_month(year, month, 1);
                    (
                        days_from_civil(year, month, 1),
                        days_from_civil(next_year, next_month, 1),
                    )
                }
                Some(day) if (1..=days_in_month(year, month)).contains(&day) => {
                    let first = days_from_civil(year, month, day);
                    (first, first + 1)
                }
                Some(_) => return None,
            }
        }
    };
    Some((
        first.saturating_mul(NS_PER_DAY),
        next.saturating_mul(NS_PER_DAY),
    ))
}

/// The numbers of a token shaped `YYYY`, `YYYY-MM`, or `YYYY-MM-DD`; the
/// calendar is not checked here.
fn date_fields(token: &str) -> Option<(i64, Option<i64>, Option<i64>)> {
    let number = |part: &str, width: usize| {
        (part.len() == width && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse::<i64>().ok())
            .flatten()
    };
    let mut parts = token.split('-');
    let year = number(parts.next()?, 4)?;
    let month = match parts.next() {
        Some(part) => Some(number(part, 2)?),
        None => None,
    };
    let day = match parts.next() {
        Some(part) => Some(number(part, 2)?),
        None => None,
    };
    parts.next().is_none().then_some((year, month, day))
}

fn offset_ns(utc_offset_minutes: i32) -> i64 {
    i64::from(utc_offset_minutes).saturating_mul(NS_PER_MINUTE)
}

/// One recognized relative-date expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Relative {
    /// `-N` days from the start of today, one day wide.
    Day(i64),
    /// A week at this offset from the current week's Monday.
    Week(i64),
    /// A month at this offset from the current month.
    Month(i64),
    /// A year at this offset from the current year.
    Year(i64),
    /// `[now − N days, now]`.
    LastDays(u32),
}

impl Relative {
    /// The bounds as instants. Calendar units are those of the caller, whose
    /// clock is `offset_ns` ahead of UTC.
    fn resolve(self, now_ns: i64, offset_ns: i64) -> (i64, i64) {
        let days = now_ns.saturating_add(offset_ns).div_euclid(NS_PER_DAY);
        let today = days.saturating_mul(NS_PER_DAY);
        let (start, end) = match self {
            Self::Day(offset) => {
                let start = today.saturating_add(offset.saturating_mul(NS_PER_DAY));
                (start, start.saturating_add(NS_PER_DAY))
            }
            Self::Week(offset) => {
                let monday = (days + 3).rem_euclid(7);
                let start = today
                    .saturating_sub(monday.saturating_mul(NS_PER_DAY))
                    .saturating_add(offset.saturating_mul(7).saturating_mul(NS_PER_DAY));
                (start, start.saturating_add(7 * NS_PER_DAY))
            }
            Self::Month(offset) => {
                let (year, month, _) = civil_from_days(days);
                let (start_year, start_month) = shift_month(year, month, offset);
                let (end_year, end_month) = shift_month(year, month, offset + 1);
                (
                    days_from_civil(start_year, start_month, 1).saturating_mul(NS_PER_DAY),
                    days_from_civil(end_year, end_month, 1).saturating_mul(NS_PER_DAY),
                )
            }
            Self::Year(offset) => {
                let (year, _, _) = civil_from_days(days);
                (
                    days_from_civil(year + offset, 1, 1).saturating_mul(NS_PER_DAY),
                    days_from_civil(year + offset + 1, 1, 1).saturating_mul(NS_PER_DAY),
                )
            }
            // Counted from the instant, not from a midnight.
            Self::LastDays(count) => {
                return (
                    now_ns.saturating_sub(i64::from(count).saturating_mul(NS_PER_DAY)),
                    now_ns.saturating_add(1),
                );
            }
        };
        (
            start.saturating_sub(offset_ns),
            end.saturating_sub(offset_ns),
        )
    }
}

fn shift_month(year: i64, month: i64, offset: i64) -> (i64, i64) {
    let zero = year
        .saturating_mul(12)
        .saturating_add(month - 1)
        .saturating_add(offset);
    (zero.div_euclid(12), zero.rem_euclid(12) + 1)
}

fn relative_date_enabled(locale: DateLocale, config: &QueryConfig) -> bool {
    config.date_locales.contains(&locale)
}

/// Match the relative-date expression starting at `index`.
fn relative_at(
    segments: &[Segment<'_>],
    folded: &[String],
    index: usize,
) -> Option<(Relative, usize, DateLocale)> {
    let words: Vec<&str> = folded
        .iter()
        .skip(index)
        .take(3)
        .enumerate()
        .map(|(offset, word)| {
            if matches!(segments.get(index + offset), Some(Segment::Word { .. })) {
                word.as_str()
            } else {
                ""
            }
        })
        .collect();
    let first = words.first().copied().unwrap_or_default();
    let second = words.get(1).copied().unwrap_or_default();
    let third = words.get(2).copied().unwrap_or_default();
    match first {
        "hoje" => return Some((Relative::Day(0), 1, DateLocale::Pt)),
        "ontem" => return Some((Relative::Day(-1), 1, DateLocale::Pt)),
        "anteontem" => return Some((Relative::Day(-2), 1, DateLocale::Pt)),
        "today" => return Some((Relative::Day(0), 1, DateLocale::En)),
        "yesterday" => return Some((Relative::Day(-1), 1, DateLocale::En)),
        "esta" if second == "semana" => return Some((Relative::Week(0), 2, DateLocale::Pt)),
        "semana" if second == "passada" => return Some((Relative::Week(-1), 2, DateLocale::Pt)),
        "este" if second == "mes" => return Some((Relative::Month(0), 2, DateLocale::Pt)),
        "mes" if second == "passado" => return Some((Relative::Month(-1), 2, DateLocale::Pt)),
        "este" if second == "ano" => return Some((Relative::Year(0), 2, DateLocale::Pt)),
        "ano" if second == "passado" => return Some((Relative::Year(-1), 2, DateLocale::Pt)),
        "this" if second == "week" => return Some((Relative::Week(0), 2, DateLocale::En)),
        "last" if second == "week" => return Some((Relative::Week(-1), 2, DateLocale::En)),
        "this" if second == "month" => return Some((Relative::Month(0), 2, DateLocale::En)),
        "last" if second == "month" => return Some((Relative::Month(-1), 2, DateLocale::En)),
        "this" if second == "year" => return Some((Relative::Year(0), 2, DateLocale::En)),
        "last" if second == "year" => return Some((Relative::Year(-1), 2, DateLocale::En)),
        "ultimos" if third == "dias" => {
            let count = parse_days(second)?;
            return Some((Relative::LastDays(count), 3, DateLocale::Pt));
        }
        "last" if third == "days" => {
            let count = parse_days(second)?;
            return Some((Relative::LastDays(count), 3, DateLocale::En));
        }
        _ => {}
    }
    None
}

fn parse_days(token: &str) -> Option<u32> {
    let count: u32 = token.parse().ok()?;
    (1..=3650).contains(&count).then_some(count)
}

// ---------------------------------------------------------------------------
// Civil-date arithmetic (UTC, no dependency)
// ---------------------------------------------------------------------------

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's
/// `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (month + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (year + i64::from(month <= 2), month, day)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
            if leap { 29 } else { 28 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-29T15:30:00Z, the WP-4.2 reference instant (a Sunday).
    const NOW: i64 = 1_795_966_200_000_000_000;

    fn default_config() -> &'static QueryConfig {
        static CONFIG: std::sync::OnceLock<QueryConfig> = std::sync::OnceLock::new();
        CONFIG.get_or_init(QueryConfig::default)
    }

    fn input(now: Option<i64>) -> FilterInput<'static> {
        FilterInput {
            config: default_config(),
            now_ns: now,
            utc_offset_minutes: 0,
            folders: None,
        }
    }

    fn day(year: i64, month: i64, day: i64) -> i64 {
        days_from_civil(year, month, day) * NS_PER_DAY
    }

    #[test]
    fn civil_arithmetic_matches_known_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_017), (2000, 3, 1));
        assert_eq!(days_from_civil(2024, 2, 29), 19_782);
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(days_in_month(2023, 2), 28);
        assert_eq!(days_in_month(2024, 2), 29);
    }

    #[test]
    fn inline_filters_are_removed_from_retriever_text() {
        // SPEC-0010-R17.
        let parsed = parse("annual report ext:pdf ext:docx", &input(None)).expect("parse");
        assert_eq!(parsed.text, "annual report");
        assert_eq!(
            parsed.filter.expect("filter").extensions,
            vec!["docx", "pdf"]
        );
        assert_eq!(parsed.fragments.len(), 2);
        assert_eq!(parsed.fragments[0].kind, FilterKind::Extension);
        assert_eq!(parsed.fragments[0].text_span, (14, 21));
        assert_eq!(
            parsed.fragments,
            vec![
                FilterFragment {
                    kind: FilterKind::Extension,
                    text_span: (14, 21)
                },
                FilterFragment {
                    kind: FilterKind::Extension,
                    text_span: (22, 30)
                }
            ]
        );
    }

    #[test]
    fn iso_date_and_range_resolve_through_the_filter() {
        // SPEC-0010-R17, R73: the range holds the whole of its last day.
        let single = parse("report date:2024-03-01", &input(None)).expect("single");
        assert_eq!(single.text, "report");
        let filter = single.filter.expect("filter");
        assert_eq!(filter.modified_after_ns, Some(day(2024, 3, 1)));
        assert_eq!(filter.modified_before_ns, Some(day(2024, 3, 2)));

        let range = parse("2024-03-01..2024-06-30", &input(None)).expect("range");
        assert_eq!(range.text, "");
        let filter = range.filter.expect("filter");
        assert_eq!(filter.modified_after_ns, Some(day(2024, 3, 1)));
        assert_eq!(filter.modified_before_ns, Some(day(2024, 7, 1)));

        // A calendar-invalid date stays literal text.
        let invalid = parse_lenient("date:2024-13-45", &input(None));
        assert_eq!(invalid.text, "date:2024-13-45");
        assert!(invalid.filter.is_none());
    }

    const NS_PER_HOUR: i64 = 3_600 * 1_000_000_000;

    fn input_at(now: i64, utc_offset_minutes: i32) -> FilterInput<'static> {
        FilterInput {
            utc_offset_minutes,
            ..input(Some(now))
        }
    }

    /// The bounds of the date filter that `query` became.
    fn bounds(query: &str, input: &FilterInput<'_>) -> (Option<i64>, Option<i64>) {
        let parsed = parse(query, input).unwrap_or_else(|error| panic!("{query}: {error}"));
        let filter = parsed
            .filter
            .unwrap_or_else(|| panic!("{query}: no filter"));
        (filter.modified_after_ns, filter.modified_before_ns)
    }

    fn between(after: i64, before: i64) -> (Option<i64>, Option<i64>) {
        (Some(after), Some(before))
    }

    #[test]
    fn today_is_the_local_day_late_in_the_evening() {
        // SPEC-0010-R72: 22:00 on 31 December, three hours west of UTC, is
        // already 1 January in UTC. Every unit follows the local calendar.
        let evening = day(2027, 1, 1) + NS_PER_HOUR;
        let west = input_at(evening, -180);
        let shift = 3 * NS_PER_HOUR;
        for (query, after, before) in [
            ("hoje", day(2026, 12, 31), day(2027, 1, 1)),
            ("yesterday", day(2026, 12, 30), day(2026, 12, 31)),
            ("this week", day(2026, 12, 28), day(2027, 1, 4)),
            ("este mês", day(2026, 12, 1), day(2027, 1, 1)),
            ("this year", day(2026, 1, 1), day(2027, 1, 1)),
        ] {
            assert_eq!(
                bounds(query, &west),
                between(after + shift, before + shift),
                "{query}"
            );
        }
        // East of UTC the next day begins before the UTC day does.
        let night = day(2026, 11, 29) + 23 * NS_PER_HOUR;
        assert_eq!(
            bounds("today", &input_at(night, 330)),
            between(
                day(2026, 11, 30) - 11 * NS_PER_HOUR / 2,
                day(2026, 12, 1) - 11 * NS_PER_HOUR / 2
            )
        );
        // "The last N days" counts from the instant, not from a midnight.
        assert_eq!(
            bounds("last 3 days", &west),
            between(evening - 3 * NS_PER_DAY, evening + 1)
        );
    }

    #[test]
    fn date_resolution_depends_only_on_now_and_offset() {
        // SPEC-0010-R72: the bounds in one offset are those of UTC at the
        // shifted instant, moved back by the offset. Nothing else enters. A
        // seeded sweep over instants of about 126 years around 1970.
        const QUERIES: [&str; 13] = [
            "hoje",
            "ontem",
            "anteontem",
            "this week",
            "last week",
            "este mês",
            "last month",
            "this year",
            "ano passado",
            "date:2024-03",
            "after:2024-03-01",
            "before:2024",
            "2024-01..2024-06",
        ];
        let mut seed = 0x5eed_u64;
        let mut draw = |span: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            i64::try_from((seed >> 1) % span).expect("span fits")
        };
        for round in 0..2_000 {
            let now = draw(8_000_000_000_000_000_000) - 4_000_000_000_000_000_000;
            let offset = i32::try_from(draw(2_881) - 1_440).expect("offset");
            let shift = i64::from(offset) * 60 * 1_000_000_000;
            let query = QUERIES[round % QUERIES.len()];
            let local = bounds(query, &input_at(now, offset));
            let (after, before) = bounds(query, &input_at(now + shift, 0));
            assert_eq!(
                local,
                (after.map(|ns| ns - shift), before.map(|ns| ns - shift)),
                "{query} at {now} with offset {offset}"
            );
        }
    }

    #[test]
    fn a_bare_date_is_text() {
        // SPEC-0010-R73: only a word says that a date filters. A range of years
        // without a word can be any pair of numbers.
        for query in [
            "2024-03-01",
            "report 2024-03-01",
            "ata 2024-03-15?",
            "report 2024-03",
            "2024",
            "2020..2024",
            "2024-03..2024",
        ] {
            let parsed = parse(query, &input(Some(NOW))).expect("parse");
            assert_eq!(parsed.text, query);
            assert!(parsed.filter.is_none(), "{query}");
            assert!(parsed.fragments.is_empty(), "{query}");
        }
    }

    #[test]
    fn after_and_before_filter_by_date() {
        // SPEC-0010-R73: `after:` holds the start of D, `before:` ends before it,
        // `date:` is the whole of D.
        let utc = input(None);
        for (query, after, before) in [
            ("after:2024-03-01", Some(day(2024, 3, 1)), None),
            ("After:2024-06", Some(day(2024, 6, 1)), None),
            ("before:2024-03-01", None, Some(day(2024, 3, 1))),
            ("BEFORE:2024", None, Some(day(2024, 1, 1))),
            ("after:2024,", Some(day(2024, 1, 1)), None),
            ("date:2024", Some(day(2024, 1, 1)), Some(day(2025, 1, 1))),
            ("Date:2024-02", Some(day(2024, 2, 1)), Some(day(2024, 3, 1))),
            (
                "date:2024-03-15",
                Some(day(2024, 3, 15)),
                Some(day(2024, 3, 16)),
            ),
            (
                "after:2024-03-01 before:2024-04",
                Some(day(2024, 3, 1)),
                Some(day(2024, 4, 1)),
            ),
            // Several filters all hold: the smallest range.
            (
                "after:2024-01 after:2024-03 date:2024",
                Some(day(2024, 3, 1)),
                Some(day(2025, 1, 1)),
            ),
        ] {
            assert_eq!(bounds(query, &utc), (after, before), "{query}");
        }
        let parsed = parse("report after:2024-03-01", &utc).expect("parse");
        assert_eq!(parsed.text, "report");
        assert_eq!(parsed.fragments[0].kind, FilterKind::Modified);
        assert_eq!(parsed.fragments[0].text_span, (7, 23));
        assert_eq!(parsed.rules, vec![QueryRule::FilterDate]);
    }

    #[test]
    fn a_date_range_includes_its_last_day() {
        // SPEC-0010-R73: from the start of D1 to the end of D2.
        for (query, after, before) in [
            (
                "date:2024-03-01..2024-06-30",
                day(2024, 3, 1),
                day(2024, 7, 1),
            ),
            ("2024-03-01..2024-06-30", day(2024, 3, 1), day(2024, 7, 1)),
            ("date:2024-01..2024-03", day(2024, 1, 1), day(2024, 4, 1)),
            ("2024-12..2024-12-31", day(2024, 12, 1), day(2025, 1, 1)),
            ("date:2023..2024", day(2023, 1, 1), day(2025, 1, 1)),
            ("2024-03-05..2024-03-05", day(2024, 3, 5), day(2024, 3, 6)),
        ] {
            assert_eq!(
                bounds(query, &input(None)),
                between(after, before),
                "{query}"
            );
        }
    }

    #[test]
    fn an_unreadable_date_value_stays_text() {
        // SPEC-0010-R73, R21: text in a search, a typed error for a caller that
        // wants to know.
        for query in [
            "after:",
            "before:",
            "date:",
            "after:yesterday",
            "date:2024-13",
            "date:2024-02-30",
            "after:2023-02-29",
            "before:2024-3-1",
            "after:2024/03/01",
            "after:2024..2025",
            "date:2024..",
            "date:..2024",
            "date:2024-06-30..2024-03-01",
            "2024-06-30..2024-03-01",
            "date:2025..2024",
        ] {
            let lenient = parse_lenient(query, &input(Some(NOW)));
            assert_eq!(lenient.text, query);
            assert!(lenient.filter.is_none(), "{query}");
            assert!(
                matches!(
                    parse(query, &input(Some(NOW))),
                    Err(RankingError::InvalidQueryFilter {
                        kind: FilterKind::Modified
                    })
                ),
                "{query}"
            );
        }
    }

    #[test]
    fn dates_that_exclude_each_other_stay_text() {
        // SPEC-0010-R73: no date can hold both, so none of the words was a
        // filter. Dropping them would search for less than the person typed.
        for query in [
            "reunião de ontem para hoje",
            "report after:2024-06 before:2024-03",
        ] {
            let lenient = parse_lenient(query, &input(Some(NOW)));
            assert_eq!(lenient.text, query);
            assert!(lenient.filter.is_none(), "{query}");
            assert!(lenient.fragments.is_empty(), "{query}");
            assert!(lenient.rules.is_empty(), "{query}");
            assert!(matches!(
                parse(query, &input(Some(NOW))),
                Err(RankingError::InvalidQueryFilter {
                    kind: FilterKind::Modified
                })
            ));
        }
        // The other filters of the query still hold.
        let parsed = parse_lenient("ontem ext:pdf hoje", &input(Some(NOW)));
        assert_eq!(parsed.text, "ontem hoje");
        let filter = parsed.filter.expect("extension filter");
        assert_eq!(filter.extensions, vec!["pdf"]);
        assert_eq!(filter.modified_after_ns, None);
        assert_eq!(filter.modified_before_ns, None);
    }

    #[test]
    fn ambiguous_numeric_date_stays_literal() {
        // SPEC-0010-R18, Q7: never guess the day/month order.
        for query in ["03/04/2025", "3/4/2025", "2025.03.04"] {
            let parsed = parse(query, &input(Some(NOW))).expect("parse");
            assert_eq!(parsed.text, query);
            assert!(parsed.filter.is_none());
            assert!(parsed.fragments.is_empty());
        }
    }

    #[test]
    fn relative_dates_pt_and_en_resolve_to_expected_ranges() {
        // SPEC-0010-R18: the §5.2 table, resolved in UTC.
        let table: &[(&str, i64, i64)] = &[
            ("hoje", day(2026, 11, 29), day(2026, 11, 30)),
            ("ontem", day(2026, 11, 28), day(2026, 11, 29)),
            ("anteontem", day(2026, 11, 27), day(2026, 11, 28)),
            ("esta semana", day(2026, 11, 23), day(2026, 11, 30)),
            ("semana passada", day(2026, 11, 16), day(2026, 11, 23)),
            ("este mês", day(2026, 11, 1), day(2026, 12, 1)),
            ("mes passado", day(2026, 10, 1), day(2026, 11, 1)),
            ("este ano", day(2026, 1, 1), day(2027, 1, 1)),
            ("ano passado", day(2025, 1, 1), day(2026, 1, 1)),
            ("today", day(2026, 11, 29), day(2026, 11, 30)),
            ("yesterday", day(2026, 11, 28), day(2026, 11, 29)),
            ("this week", day(2026, 11, 23), day(2026, 11, 30)),
            ("last week", day(2026, 11, 16), day(2026, 11, 23)),
            ("this month", day(2026, 11, 1), day(2026, 12, 1)),
            ("last month", day(2026, 10, 1), day(2026, 11, 1)),
            ("this year", day(2026, 1, 1), day(2027, 1, 1)),
            ("last year", day(2025, 1, 1), day(2026, 1, 1)),
            ("últimos 7 dias", NOW - 7 * NS_PER_DAY, NOW + 1),
            ("last 3 days", NOW - 3 * NS_PER_DAY, NOW + 1),
        ];
        for (query, after, before) in table {
            let parsed = parse(&format!("budget {query}"), &input(Some(NOW)))
                .unwrap_or_else(|error| panic!("{query}: {error}"));
            let filter = parsed
                .filter
                .unwrap_or_else(|| panic!("{query}: no filter"));
            assert_eq!(filter.modified_after_ns, Some(*after), "{query}");
            assert_eq!(filter.modified_before_ns, Some(*before), "{query}");
            assert!(
                parsed.text.starts_with("budget"),
                "{query}: {}",
                parsed.text
            );
        }
    }

    #[test]
    fn relative_dates_need_a_supplied_now() {
        // SPEC-0010-R18: never read the wall clock; without `now`, literal text.
        let parsed = parse("hoje", &input(None)).expect("parse");
        assert_eq!(parsed.text, "hoje");
        assert!(parsed.filter.is_none());
        // A locale that is not enabled stays literal even with `now`.
        let config = QueryConfig {
            date_locales: vec![DateLocale::En],
            ..QueryConfig::default()
        };
        let english_only = FilterInput {
            config: &config,
            now_ns: Some(NOW),
            utc_offset_minutes: 0,
            folders: None,
        };
        assert_eq!(parse("hoje", &english_only).expect("pt").text, "hoje");
        assert!(parse("hoje", &english_only).expect("pt").filter.is_none());
        assert!(parse("today", &english_only).expect("en").filter.is_some());
    }

    #[test]
    fn date_resolution_depends_only_on_supplied_now() {
        // SPEC-0010-R18: same query, same supplied now, same bounds.
        let first = parse("hoje", &input(Some(NOW))).expect("first");
        let second = parse("hoje", &input(Some(NOW))).expect("second");
        assert_eq!(first, second);
        let later = parse("hoje", &input(Some(NOW + NS_PER_DAY))).expect("later");
        assert_ne!(first.filter, later.filter);
    }

    #[test]
    fn filters_can_be_disabled_entirely() {
        // SPEC-0010-R2: `query.filters_enabled` is observable.
        let config = QueryConfig {
            filters_enabled: false,
            ..QueryConfig::default()
        };
        let disabled = FilterInput {
            config: &config,
            now_ns: Some(NOW),
            utc_offset_minutes: 0,
            folders: None,
        };
        let parsed = parse("annual ext:pdf", &disabled).expect("parse");
        assert_eq!(parsed.text, "annual ext:pdf");
        assert!(parsed.filter.is_none());
        assert!(parsed.fragments.is_empty());
    }

    #[test]
    fn unbalanced_quote_is_literal_text() {
        // §5.2: an unbalanced quote never invents a phrase.
        let parsed = parse("\"annual report", &input(None)).expect("parse");
        assert!(parsed.phrases.is_empty());
        assert_eq!(parsed.text, "\"annual report");
        let typographic = parse("“annual report", &input(None)).expect("parse");
        assert!(typographic.phrases.is_empty());
    }

    #[test]
    fn quoted_phrases_keep_their_inner_spacing() {
        let parsed = parse("\"annual  report\" ext:pdf", &input(None)).expect("parse");
        assert_eq!(parsed.phrases, vec!["annual  report".to_string()]);
        assert_eq!(parsed.text, "annual  report");
    }

    #[test]
    fn malformed_filter_is_typed_or_literal() {
        // SPEC-0010-R21: a typed error in strict mode, literal text otherwise.
        let error = parse("ext:", &input(None)).expect_err("empty value");
        assert!(matches!(
            error,
            RankingError::InvalidQueryFilter {
                kind: FilterKind::Extension
            }
        ));
        let error = parse("ext:pdf;rm -rf", &input(None)).expect_err("bad value");
        assert!(matches!(
            error,
            RankingError::InvalidQueryFilter {
                kind: FilterKind::Extension
            }
        ));
        let lenient = parse_lenient("ext:", &input(None));
        assert_eq!(lenient.text, "ext:");
        assert!(lenient.filter.is_none());
        // An unrecognised prefix stays text.
        let unknown = parse("foo:bar budget", &input(None)).expect("unknown prefix");
        assert_eq!(unknown.text, "foo:bar budget");
    }

    /// Knows the folders whose chains are listed, already folded.
    #[derive(Debug)]
    struct Folders(&'static [&'static [&'static str]]);

    impl FolderNames for Folders {
        fn find_folder(&self, names: &[&str]) -> Option<Vec<String>> {
            let chain: Vec<String> = names.iter().map(|name| fold(name)).collect();
            self.0
                .iter()
                .any(|known| known.iter().copied().eq(chain.iter().map(String::as_str)))
                .then_some(chain)
        }
    }

    fn knowing(folders: &Folders) -> FilterInput<'_> {
        FilterInput {
            folders: Some(folders),
            ..input(None)
        }
    }

    fn chains(parsed: &ParsedFilters) -> Vec<Vec<&str>> {
        let filter = parsed.filter.as_ref().expect("filter");
        filter
            .folders
            .iter()
            .map(|chain| chain.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn in_asks_for_the_chain_of_folders() {
        // SPEC-0010-R74: the names of an `in:` value, however they are written.
        let folders = Folders(&[
            &["reports"],
            &["reports", "2024"],
            &["a", "b", "c"],
            &["annual reports"],
        ]);
        let input = knowing(&folders);
        for (query, expected) in [
            ("in:Reports budget", &["reports"][..]),
            ("in:Reports/2024 budget", &["reports", "2024"]),
            (r"in:Reports\2024\ budget", &["reports", "2024"]),
            ("in:a/b/c budget", &["a", "b", "c"]),
            ("in:\"annual reports\" budget", &["annual reports"]),
            ("in: \"Reports/2024\" budget", &["reports", "2024"]),
        ] {
            let parsed = parse(query, &input).unwrap_or_else(|error| panic!("{query}: {error}"));
            assert_eq!(chains(&parsed), vec![expected.to_vec()], "{query}");
            assert_eq!(parsed.text, "budget", "{query}");
            assert_eq!(parsed.fragments[0].kind, FilterKind::Folder, "{query}");
        }
        // Several filters of one query must all hold.
        let both = parse("in:reports in:a/b/c", &input).expect("two folders");
        assert_eq!(chains(&both), vec![vec!["reports"], vec!["a", "b", "c"]]);
    }

    #[test]
    fn in_with_an_unknown_folder_stays_text() {
        // SPEC-0010-R74, R21: text in a search, a typed error for a caller that
        // wants to know. `.`, `..`, and an empty part are not names.
        let folders = Folders(&[&["reports"], &["..", "secrets"], &["reports", "", "2024"]]);
        let input = knowing(&folders);
        for query in [
            "in:invoices budget",
            "in:report budget",
            "in:../secrets budget",
            "in:./reports budget",
            "in:reports//2024 budget",
            "in:/ budget",
            "in:",
        ] {
            let lenient = parse_lenient(query, &input);
            assert_eq!(lenient.text, query);
            assert!(lenient.filter.is_none(), "{query}");
            assert!(
                matches!(
                    parse(query, &input),
                    Err(RankingError::InvalidQueryFilter {
                        kind: FilterKind::Folder
                    })
                ),
                "{query}"
            );
        }
        // Without anyone to ask no folder exists. A quoted value is kept too.
        let none = parse_lenient("in:\"annual reports\" budget", &self::input(None));
        assert_eq!(none.text, "in: annual reports budget");
        assert!(none.phrases.is_empty());
        assert!(none.filter.is_none());
    }

    // SPEC-0002-R77
    #[test]
    fn a_typed_filter_has_the_bytes_of_its_piece() {
        // Accents typed as two characters, quotes, runs of spaces, the same
        // filter twice, and a filter at the start and at the end.
        let folders = Folders(&[&["relatorios 2024"]]);
        let input = FilterInput {
            folders: Some(&folders),
            ..input_at(NOW, -180)
        };
        let query = "EXT:PDF,.docx  relato\u{301}rio in:\"Relato\u{301}rios 2024\" \
                     \"a  b\" last  week? after:2024-03-01 EXT:PDF,.docx";
        let parsed = parse(query, &input).expect("parse");
        let typed: Vec<_> = parsed
            .typed
            .iter()
            .map(|filter| {
                (
                    filter.kind,
                    &query[filter.start_utf8 as usize..filter.end_utf8 as usize],
                    filter.value.as_str(),
                    (filter.after_ns, filter.before_ns),
                )
            })
            .collect();
        let shift = 3 * NS_PER_HOUR;
        let none = (None, None);
        assert_eq!(
            typed,
            [
                (FilterKind::Extension, "EXT:PDF,.docx", "PDF,.docx", none),
                (
                    FilterKind::Folder,
                    "in:\"Relato\u{301}rios 2024\"",
                    "Relato\u{301}rios 2024",
                    none
                ),
                (
                    FilterKind::Modified,
                    "last  week?",
                    "last  week?",
                    between(day(2026, 11, 16) + shift, day(2026, 11, 23) + shift)
                ),
                (
                    FilterKind::Modified,
                    "after:2024-03-01",
                    "after:2024-03-01",
                    (Some(day(2024, 3, 1) + shift), None)
                ),
                (FilterKind::Extension, "EXT:PDF,.docx", "PDF,.docx", none),
            ]
        );
        assert_eq!(parsed.typed.len(), parsed.fragments.len());
        // A space after `in:` belongs to the piece, and not to the value.
        let spaced = parse("x in: \"Relato\u{301}rios 2024\"", &input).expect("parse");
        assert_eq!(
            (spaced.typed[0].start_utf8, spaced.typed[0].value.as_str()),
            (2, "Relato\u{301}rios 2024")
        );
        // What the person typed is not for a log.
        let shown = format!("{:?}", parsed.typed);
        for secret in ["PDF", "2024", "week", "rios", &shift.to_string()] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
        assert!(shown.contains("start_utf8"));
    }

    // SPEC-0002-R77
    #[test]
    fn words_that_stay_text_name_no_filter() {
        let now = input(Some(NOW));
        for query in [
            "plain words",
            "ext: in:nowhere after:soon",
            "report 2024-03-01 2020..2024 03/04/2025",
            "\"last week\" \"ext:pdf\"",
            // Dates that exclude each other are all text.
            "ontem hoje",
        ] {
            let parsed = parse_lenient(query, &now);
            assert!(parsed.typed.is_empty(), "{query}");
        }
        assert!(parse_lenient("hoje", &input(None)).typed.is_empty());
        // The other filters of such a query still hold, and are named.
        let parsed = parse_lenient("ontem ext:pdf hoje", &now);
        assert_eq!(parsed.typed.len(), 1);
        assert_eq!(
            (parsed.typed[0].start_utf8, parsed.typed[0].end_utf8),
            (6, 13)
        );
    }

    #[test]
    fn scan_splits_words_and_quoted_spans_with_char_offsets() {
        let segments = scan("one \"two words\" three");
        assert_eq!(
            segments,
            vec![
                Segment::Word {
                    text: "one",
                    start: 0,
                    end: 3
                },
                Segment::Quoted {
                    text: "two words",
                    start: 4,
                    end: 15
                },
                Segment::Word {
                    text: "three",
                    start: 16,
                    end: 21
                },
            ]
        );
    }

    #[test]
    fn filters_never_panic_on_hostile_queries() {
        // SPEC-0010-R21.
        let hostile = [
            "",
            "   ",
            "\"",
            "\"\"",
            "“”",
            "ext:",
            "in:",
            "in:",
            "2024-",
            "2024-02-30",
            "0000-00-00",
            "2024-03-01..",
            "..2024-03-01",
            "2024-03-01..2023-01-01",
            "últimos dias",
            "last 0 days",
            "last 99999999999 days",
            "\u{0}ext:pdf",
            "🦀 nowadays",
        ];
        for query in hostile {
            let _ = parse(query, &input(Some(NOW)));
            let _ = parse_lenient(query, &input(Some(NOW)));
        }
    }
}
