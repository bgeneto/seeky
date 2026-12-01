//! Inline metadata filters (SPEC-0010 §5.2, R17, R18).
//!
//! The scanner splits the query into words and balanced quoted spans, then
//! removes the spans that parse as a filter: `ext:`, `in:`, an ISO-8601 date or
//! date range, and the Portuguese or English relative-date expressions of §5.2.
//! A relative date resolves only against a caller-supplied `now`, never the wall
//! clock (R18); without one the expression stays literal text. An ambiguous
//! numeric date (`03/04/2025`) is never a filter (Q7).
//!
//! Parsing is total: [`parse`] reports a recognized prefix with an unusable
//! value as [`RankingError::InvalidQueryFilter`], and [`parse_lenient`] keeps
//! such a token as literal query text instead, which is what the pipeline uses
//! so a typo never fails a search.

use crate::RankingError;
use crate::query::classify::trim_token;
use crate::query::normalize::{fold, nfc};
use seeky_core::{
    DateLocale, FilterFragment, FilterKind, FolderFilter, MetadataFilter, QueryConfig, QueryRule,
    RootId,
};

/// Nanoseconds in one UTC day.
pub const NS_PER_DAY: i64 = 86_400_000_000_000;

/// A registered corpus root the `in:` filter can resolve against.
///
/// The analyzer never reads the filesystem: the caller supplies the registry the
/// engine already resolved (SPEC-0002 §9.4.3).
#[derive(Clone, Copy, Debug)]
pub struct QueryRoot<'a> {
    /// Root identity recorded in the index.
    pub id: &'a str,
    /// Absolute, forward-slash root prefix ending in `/`.
    pub absolute_prefix: &'a str,
}

/// Inputs of one filter pass.
#[derive(Clone, Copy, Debug)]
pub struct FilterInput<'a> {
    /// Analysis configuration of the pass.
    pub config: &'a QueryConfig,
    /// Caller-supplied UTC instant in nanoseconds; `None` leaves relative dates
    /// literal (no ambient clock).
    pub now_ns: Option<i64>,
    /// Registered roots for `in:`.
    pub roots: &'a [QueryRoot<'a>],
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
    /// The filter the fragments built, when any predicate is active.
    pub filter: Option<MetadataFilter>,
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
/// [`RankingError::InvalidQueryFilter`] when a recognized prefix (`ext:`, `in:`)
/// carries a value that cannot become a filter, or when two date bounds invert.
#[allow(clippy::too_many_lines)]
pub fn parse(query: &str, input: &FilterInput<'_>) -> Result<ParsedFilters, RankingError> {
    walk(query, input, true)
}

/// Parse the inline filters, keeping any unusable token as literal text.
#[must_use]
pub fn parse_lenient(query: &str, input: &FilterInput<'_>) -> ParsedFilters {
    match walk(query, input, false) {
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
            walk(query, &disabled, false).unwrap_or_else(|_| ParsedFilters {
                text: nfc(query),
                raw_text: nfc(query),
                ..ParsedFilters::default()
            })
        }
    }
}

/// Builder of one `MetadataFilter` from the removed fragments.
#[derive(Default)]
struct Builder {
    extensions: Vec<String>,
    after: Option<i64>,
    before: Option<i64>,
    folder: Option<FolderFilter>,
}

impl Builder {
    fn widen_after(&mut self, value: i64) {
        self.after = Some(self.after.map_or(value, |current| current.max(value)));
    }

    fn narrow_before(&mut self, value: i64) {
        self.before = Some(self.before.map_or(value, |current| current.min(value)));
    }

    fn finish(self) -> Option<MetadataFilter> {
        if self.extensions.is_empty()
            && self.after.is_none()
            && self.before.is_none()
            && self.folder.is_none()
        {
            return None;
        }
        let mut extensions = self.extensions;
        extensions.sort();
        extensions.dedup();
        Some(MetadataFilter {
            extensions,
            modified_after_ns: self.after,
            modified_before_ns: self.before,
            folder: self.folder,
            min_bytes: None,
            max_bytes: None,
        })
    }
}

fn walk(query: &str, input: &FilterInput<'_>, strict: bool) -> Result<ParsedFilters, RankingError> {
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
                            parsed.fragments.push(FilterFragment {
                                kind: FilterKind::Extension,
                                text_span: (start, end),
                            });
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
                    match resolve_folder(&value, input.roots) {
                        Some(folder) => {
                            if builder.folder.is_some() {
                                if strict {
                                    return Err(RankingError::InvalidQueryFilter {
                                        kind: FilterKind::Folder,
                                    });
                                }
                                keep_literal(&mut kept, &segments, index, consumed);
                            } else {
                                builder.folder = Some(folder);
                                parsed.fragments.push(FilterFragment {
                                    kind: FilterKind::Folder,
                                    text_span: (start, span_end),
                                });
                                parsed.rules.push(QueryRule::FilterFolder);
                            }
                        }
                        None if input.roots.is_empty() => {
                            // No registry: `in:` cannot resolve and stays text.
                            keep_literal(&mut kept, &segments, index, consumed);
                        }
                        None => {
                            if strict {
                                return Err(RankingError::InvalidQueryFilter {
                                    kind: FilterKind::Folder,
                                });
                            }
                            keep_literal(&mut kept, &segments, index, consumed);
                        }
                    }
                    index += consumed;
                    continue;
                }
                if let Some((after, before)) = parse_iso(&folded[index]) {
                    builder.widen_after(after);
                    builder.narrow_before(before);
                    parsed.fragments.push(FilterFragment {
                        kind: FilterKind::Modified,
                        text_span: (start, end),
                    });
                    parsed.rules.push(QueryRule::FilterDate);
                    index += 1;
                    continue;
                }
                if let Some((relative, words, locale)) = relative_at(&segments, &folded, index)
                    && relative_date_enabled(locale, input.config)
                    && let Some(now) = input.now_ns
                {
                    let (after, before) = relative.resolve(now);
                    builder.widen_after(after);
                    builder.narrow_before(before);
                    parsed.fragments.push(FilterFragment {
                        kind: FilterKind::Modified,
                        text_span: (
                            start,
                            segments
                                .get(index + words - 1)
                                .map_or(end, |segment| segment.span().1),
                        ),
                    });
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
        builder.after = None;
        builder.before = None;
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

/// Resolve an `in:` value against the registered roots of the pass.
fn resolve_folder(value: &str, roots: &[QueryRoot<'_>]) -> Option<FolderFilter> {
    let raw = value.trim().trim_matches('"');
    let normalized = raw.replace('\\', "/");
    let prefix = normalized.trim().trim_matches('/');
    if prefix.is_empty() {
        return None;
    }
    let mut segments = prefix.split('/');
    let first = segments.next()?;
    if first.is_empty() || first == "." || first == ".." {
        return None;
    }
    if prefix
        .split('/')
        .any(|part| part == "." || part == ".." || part.is_empty())
    {
        return None;
    }
    let relative_prefix = format!("{prefix}/");
    if roots.is_empty() {
        return None;
    }
    if roots.len() == 1 {
        return Some(FolderFilter {
            root_id: RootId::from(roots[0].id),
            relative_prefix,
        });
    }
    let named: Vec<&QueryRoot<'_>> = roots
        .iter()
        .filter(|root| root.id.eq_ignore_ascii_case(first))
        .collect();
    match named.as_slice() {
        [root] => {
            let rest = prefix.split_once('/').map(|(_, rest)| rest)?;
            Some(FolderFilter {
                root_id: RootId::from(root.id),
                relative_prefix: format!("{rest}/"),
            })
        }
        _ => None,
    }
}

/// Parse an ISO-8601 date or date range into an inclusive lower and exclusive
/// upper bound in UTC nanoseconds.
fn parse_iso(token: &str) -> Option<(i64, i64)> {
    if let Some((start, end)) = token.split_once("..") {
        let after = iso_day(start)?;
        let before = iso_day(end)?;
        if after >= before {
            return None;
        }
        return Some((after, before));
    }
    let after = iso_day(token)?;
    Some((after, after.saturating_add(NS_PER_DAY)))
}

/// Parse exactly `YYYY-MM-DD` into the UTC start of that day.
fn iso_day(token: &str) -> Option<i64> {
    let bytes = token.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return None;
    }
    let year: i64 = token[0..4].parse().ok()?;
    let month: i64 = token[5..7].parse().ok()?;
    let day: i64 = token[8..10].parse().ok()?;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    Some(days_from_civil(year, month, day).saturating_mul(NS_PER_DAY))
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
    fn resolve(self, now_ns: i64) -> (i64, i64) {
        let days = now_ns.div_euclid(NS_PER_DAY);
        let today = days.saturating_mul(NS_PER_DAY);
        match self {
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
            Self::LastDays(count) => (
                now_ns.saturating_sub(i64::from(count).saturating_mul(NS_PER_DAY)),
                now_ns.saturating_add(1),
            ),
        }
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
            roots: &[],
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
        // SPEC-0010-R17, R18: the range end is exclusive.
        let single = parse("report 2024-03-01", &input(None)).expect("single");
        assert_eq!(single.text, "report");
        let filter = single.filter.expect("filter");
        assert_eq!(filter.modified_after_ns, Some(day(2024, 3, 1)));
        assert_eq!(filter.modified_before_ns, Some(day(2024, 3, 2)));

        let range = parse("2024-03-01..2024-06-30", &input(None)).expect("range");
        assert_eq!(range.text, "");
        let filter = range.filter.expect("filter");
        assert_eq!(filter.modified_after_ns, Some(day(2024, 3, 1)));
        assert_eq!(filter.modified_before_ns, Some(day(2024, 6, 30)));

        // A calendar-invalid date stays literal text.
        let invalid = parse("2024-13-45", &input(None)).expect("invalid");
        assert_eq!(invalid.text, "2024-13-45");
        assert!(invalid.filter.is_none());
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
            roots: &[],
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
            roots: &[],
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

    #[test]
    fn folder_filter_resolves_against_registered_roots() {
        let roots = [QueryRoot {
            id: "root-1",
            absolute_prefix: "C:/corpus/",
        }];
        let with_roots = FilterInput {
            config: default_config(),
            now_ns: None,
            roots: &roots,
        };
        let parsed = parse("in:Reports/2024 budget", &with_roots).expect("folder");
        assert_eq!(parsed.text, "budget");
        let filter = parsed.filter.expect("filter");
        let folder = filter.folder.expect("folder");
        assert_eq!(folder.root_id, "root-1");
        assert_eq!(folder.relative_prefix, "Reports/2024/");
        assert_eq!(parsed.fragments[0].kind, FilterKind::Folder);

        // Quoted folder values work too.
        let quoted = parse("in:\"annual reports\"", &with_roots).expect("quoted folder");
        assert_eq!(quoted.text, "");
        assert_eq!(
            quoted
                .filter
                .expect("filter")
                .folder
                .expect("folder")
                .relative_prefix,
            "annual reports/"
        );

        // A traversal segment is rejected as a typed filter error.
        let traversal = parse("in:../secrets", &with_roots).expect_err("traversal");
        assert!(matches!(
            traversal,
            RankingError::InvalidQueryFilter {
                kind: FilterKind::Folder
            }
        ));
        // Two folders in one query are ambiguous.
        let twice = parse("in:Reports in:Contracts", &with_roots).expect_err("twice");
        assert!(matches!(
            twice,
            RankingError::InvalidQueryFilter {
                kind: FilterKind::Folder
            }
        ));
    }

    #[test]
    fn folder_without_a_registry_stays_literal_text() {
        // The engine path supplies no roots until the shell passes them; the
        // token is text, never an error (R21).
        let parsed = parse("in:Reports budget", &input(None)).expect("parse");
        assert_eq!(parsed.text, "in:Reports budget");
        assert!(parsed.filter.is_none());
        // A quoted folder value is kept too, not silently dropped.
        let quoted = parse("in:\"annual reports\" budget", &input(None)).expect("parse");
        assert_eq!(quoted.text, "in: annual reports budget");
        assert!(quoted.phrases.is_empty());
        assert!(quoted.filter.is_none());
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
