//! Identifier, filename-like, and query-class rules (SPEC-0010 §5.2, R15, R16, R19).
//!
//! Every rule here is a deterministic pattern over one NFC token (ASCII-case
//! insensitive where noted). Nothing consults the index: the same query yields
//! the same classification on every machine. The extension registry is the only
//! external input, because §5.2 forbids a hardcoded extension list (P8).

use super::normalize::is_combining_mark;
use seeky_core::{QueryClass, QueryClassRules, QueryRule};

/// Whether a token has a path separator and at least one component.
#[must_use]
pub fn has_path_separator(token: &str) -> bool {
    token.contains(['/', '\\']) && token.split(['/', '\\']).any(|part| !part.is_empty())
}

/// The identifier rule that matches a token, checked in table order.
///
/// Order matters only for reporting: a UUID is also a code-shaped token, and
/// the table names the most specific match first.
#[must_use]
pub fn identifier_rule(token: &str) -> Option<QueryRule> {
    let token = trim_token(token);
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return None;
    }
    if is_uuid(token) {
        return Some(QueryRule::IdentifierUuid);
    }
    if is_hash(token) {
        return Some(QueryRule::IdentifierHash);
    }
    if is_version(token) {
        return Some(QueryRule::IdentifierVersion);
    }
    if is_email(token) {
        return Some(QueryRule::IdentifierEmail);
    }
    if has_path_separator(token) {
        return Some(QueryRule::IdentifierPath);
    }
    if is_code(token) {
        return Some(QueryRule::IdentifierCode);
    }
    None
}

/// A token without the punctuation at both ends. A path separator stays, and
/// so does `°`, which makes `1°` an ordinal.
#[must_use]
pub(crate) fn trim_punctuation(token: &str) -> &str {
    token.trim_matches(|c: char| {
        !(c.is_alphanumeric() || is_combining_mark(c) || matches!(c, '/' | '\\' | '°'))
    })
}

/// The rule that makes a token a code, if one does (SPEC-0010-R83). The
/// punctuation around it is not part of it: `(XT-6578),` is a code.
///
/// `extensions` is the registry of the index: a path is a code when it ends in
/// the name of a file.
#[must_use]
pub(crate) fn code_rule(token: &str, extensions: &[String]) -> Option<QueryRule> {
    let token = trim_punctuation(token);
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return None;
    }
    if is_uuid(token) {
        return Some(QueryRule::IdentifierUuid);
    }
    if is_hash(token) {
        return Some(QueryRule::IdentifierHash);
    }
    if is_version(token) {
        return Some(QueryRule::IdentifierVersion);
    }
    if is_email(token) {
        return Some(QueryRule::IdentifierEmail);
    }
    if has_path_separator(token) {
        let last = token.rsplit(['/', '\\']).next().unwrap_or_default();
        return is_file_name(last, extensions).then_some(QueryRule::IdentifierPath);
    }
    has_code_shape(token).then_some(QueryRule::IdentifierCode)
}

/// Whether a name ends in an extension of the registry.
fn is_file_name(name: &str, extensions: &[String]) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && extensions
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

/// Letters together with at least three digits, joined by nothing, `-`, or `_`.
/// The digits of a year or of a date do not count, and a small letter before a
/// capital one makes a glued name.
fn has_code_shape(token: &str) -> bool {
    (4..=32).contains(&token.len())
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && token.bytes().any(|byte| byte.is_ascii_alphabetic())
        && !has_small_before_capital(token)
        && code_digits(token) >= 3
}

/// How many digits an ASCII token has outside of its years and dates.
fn code_digits(token: &str) -> usize {
    let mut rest = token.trim_start_matches(|c: char| !c.is_ascii_digit());
    let mut digits = 0;
    while !rest.is_empty() {
        let run = rest.bytes().take_while(u8::is_ascii_digit).count();
        let year = run == 4 && matches!(rest[..4].parse(), Ok(1900..=2099));
        let date = rest.get(..10).is_some_and(is_iso_date)
            && !rest[10..].starts_with(|c: char| c.is_ascii_digit());
        if !year && !date {
            digits += run;
        }
        rest =
            rest[if date { 10 } else { run }..].trim_start_matches(|c: char| !c.is_ascii_digit());
    }
    digits
}

fn has_small_before_capital(token: &str) -> bool {
    token
        .as_bytes()
        .windows(2)
        .any(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase())
}

/// The filename-like rule that matches a token, checked in table order.
///
/// `extensions` is the lowercase, dotless extension set recorded in the index
/// metadata; an empty set recognises no extension token (never a hardcoded
/// list). A path separator is recognised without the registry because it is a
/// syntax fact of the query.
#[must_use]
pub fn filename_rule(token: &str, extensions: &[String]) -> Option<QueryRule> {
    let token = trim_token(token);
    if token.is_empty() {
        return None;
    }
    if has_path_separator(token) {
        return Some(QueryRule::FilenamePathSeparator);
    }
    if let Some(extension) = trailing_extension(token)
        && extensions
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    {
        return Some(QueryRule::FilenameExtension);
    }
    if is_snake_case(token) {
        return Some(QueryRule::FilenameSnakeCase);
    }
    if is_camel_case(token) {
        return Some(QueryRule::FilenameCamelCase);
    }
    None
}

/// Whether two adjacent tokens have the `<name> <ext>` known-item shape.
#[must_use]
pub fn is_known_item_pair(name: &str, extension: &str, extensions: &[String]) -> bool {
    !name.is_empty()
        && !extension.contains('.')
        && extensions
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
}

/// Everything the class table reads; all of it is analysis output, never text
/// at report time.
#[derive(Clone, Copy, Debug)]
pub struct ClassInput<'a> {
    /// Identifier rules that matched a token.
    pub identifiers: &'a [QueryRule],
    /// Whether a filename-like rule matched.
    pub filename_like: bool,
    /// Whether a `<name> <ext>` pair matched.
    pub known_item_shape: bool,
    /// Analysis term count per quoted phrase.
    pub phrase_term_counts: &'a [usize],
    /// Folded content terms the analysis kept.
    pub content_terms: usize,
}

/// Assign exactly one class by the ordered §5.2 table; the first row wins.
#[must_use]
pub fn classify(input: &ClassInput<'_>, rules: &QueryClassRules) -> (QueryClass, QueryRule) {
    // Row 1: identifier-bearing, unless the config keeps phrases authoritative.
    if !input.identifiers.is_empty()
        && (!rules.identifier_requires_no_phrase || input.phrase_term_counts.is_empty())
    {
        return (QueryClass::Identifier, QueryRule::ClassIdentifier);
    }
    // Row 2: known-item shape, filename-like, or one short quoted phrase.
    let single_short_phrase = input.phrase_term_counts.len() == 1
        && input.phrase_term_counts[0] <= rules.navigational_max_phrase_terms;
    if input.filename_like || input.known_item_shape || single_short_phrase {
        return (QueryClass::Navigational, QueryRule::ClassNavigational);
    }
    // Row 3: broad topical query.
    if input.content_terms >= rules.conceptual_min_terms
        && input.identifiers.is_empty()
        && !input.filename_like
    {
        return (QueryClass::Conceptual, QueryRule::ClassConceptual);
    }
    (QueryClass::Mixed, QueryRule::ClassMixed)
}

/// Strip the punctuation a tokenizer leaves around a word, keeping `.`, `/`,
/// `\`, `@`, `-`, and `_` because they carry the rules' meaning.
#[must_use]
pub fn trim_token(token: &str) -> &str {
    let trimmed = token.trim_matches(|character: char| {
        matches!(
            character,
            ',' | ';'
                | ':'
                | '!'
                | '?'
                | '"'
                | '\''
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
        )
    });
    if trimmed.len() > 1
        && let Some(without_period) = trimmed.strip_suffix('.')
    {
        return without_period;
    }
    trimmed
}

fn is_uuid(token: &str) -> bool {
    let mut groups = token.split('-');
    let expected = [8, 4, 4, 4, 12];
    for width in expected {
        let Some(group) = groups.next() else {
            return false;
        };
        if group.chars().count() != width || !group.chars().all(|c| c.is_ascii_hexdigit()) {
            return false;
        }
    }
    groups.next().is_none()
}

fn is_hash(token: &str) -> bool {
    let length = token.chars().count();
    matches!(length, 32 | 40 | 64) && token.chars().all(|c| c.is_ascii_hexdigit())
}

fn is_code(token: &str) -> bool {
    let length = token.chars().count();
    if !(4..=32).contains(&length) {
        return false;
    }
    if !token
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return false;
    }
    let digit = token.chars().any(|c| c.is_ascii_digit());
    let letter = token.chars().any(|c| c.is_ascii_alphabetic());
    digit && letter && !is_iso_date(token)
}

/// `YYYY-MM-DD` is a date, never a code (§5.2, "not a date").
pub(crate) fn is_iso_date(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..].iter().all(u8::is_ascii_digit)
}

fn is_version(token: &str) -> bool {
    let rest = token
        .strip_prefix('v')
        .or_else(|| token.strip_prefix('V'))
        .unwrap_or(token);
    let mut parts = rest.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    if major.is_empty() || !major.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let Some(minor) = parts.next() else {
        return false;
    };
    if minor.is_empty() || !minor.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    // Optional patch, then an optional `-<alnum>` suffix on the last group.
    let mut tail = parts.next();
    if let Some(segment) = tail
        && segment.contains('-')
    {
        let (patch, suffix) = segment.split_once('-').unwrap_or((segment, ""));
        if patch.is_empty() || !patch.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_alphanumeric()) {
            return false;
        }
        tail = None;
    }
    if let Some(segment) = tail
        && (segment.is_empty() || !segment.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    parts.next().is_none()
}

fn is_email(token: &str) -> bool {
    let mut parts = token.split('@');
    let Some(local) = parts.next() else {
        return false;
    };
    let Some(domain) = parts.next() else {
        return false;
    };
    if parts.next().is_some() || local.is_empty() || domain.is_empty() {
        return false;
    }
    if !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.') {
        return false;
    }
    !token.chars().any(char::is_whitespace)
}

fn trailing_extension(token: &str) -> Option<&str> {
    let trimmed = trim_token(token);
    let (stem, extension) = trimmed.rsplit_once('.')?;
    // `.pdf` is an extension token; a trailing or embedded dot alone is not.
    if extension.is_empty() || (stem.is_empty() && !trimmed.starts_with('.')) {
        return None;
    }
    if extension.chars().count() > 16 || !extension.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(extension)
}

fn is_snake_case(token: &str) -> bool {
    token.chars().count() >= 3
        && token.contains('_')
        && !token.starts_with('_')
        && !token.ends_with('_')
        && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && token
            .split('_')
            .all(|part| !part.is_empty() && part.chars().any(|c| c.is_ascii_alphanumeric()))
}

fn is_camel_case(token: &str) -> bool {
    token.chars().count() >= 4
        && token.chars().all(|c| c.is_ascii_alphabetic())
        && has_small_before_capital(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extensions() -> Vec<String> {
        vec!["pdf".into(), "docx".into(), "txt".into()]
    }

    #[test]
    fn identifier_detection_matches_the_rule_table() {
        // SPEC-0010-R15: one fixture per rule of the §5.2 table.
        let table: &[(&str, QueryRule)] = &[
            (
                "123e4567-e89b-12d3-a456-426614174000",
                QueryRule::IdentifierUuid,
            ),
            (
                "d41d8cd98f00b204e9800998ecf8427e",
                QueryRule::IdentifierHash,
            ),
            (
                "da39a3ee5e6b4b0d3255bfef95601890afd80709",
                QueryRule::IdentifierHash,
            ),
            (
                "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                QueryRule::IdentifierHash,
            ),
            ("ERR-4031A", QueryRule::IdentifierCode),
            ("INV20240017", QueryRule::IdentifierCode),
            ("v1.2", QueryRule::IdentifierVersion),
            ("v2.0.1", QueryRule::IdentifierVersion),
            ("1.4.0-beta", QueryRule::IdentifierVersion),
            ("ana.silva@example.pt", QueryRule::IdentifierEmail),
            ("Reports/2024/annual.pdf", QueryRule::IdentifierPath),
            (r"Reports\2024\annual.pdf", QueryRule::IdentifierPath),
        ];
        for (token, rule) in table {
            assert_eq!(identifier_rule(token), Some(*rule), "{token}");
        }
        // Non-identifier tokens stay unrecognised.
        for token in [
            "annual",
            "report",
            "2024",
            "renewal",
            "Renovacao",
            "a1",
            "é",
            "v1",
            "1.2.3.4",
        ] {
            assert_eq!(identifier_rule(token), None, "{token}");
        }
    }

    fn is_a_code(token: &str) -> bool {
        code_rule(token, &extensions()).is_some()
    }

    #[test]
    fn a_code_needs_three_digits() {
        // SPEC-0010-R83.
        for code in ["ERR-4031A", "abc123", "XT6578", "E_312", "INV20240017"] {
            assert!(is_a_code(code), "{code}");
        }
        for word in [
            "aula10",
            "covid-19",
            "ab12",
            "A1",
            "123",
            "2024-03-15",
            "123-456",
        ] {
            assert!(!is_a_code(word), "{word}");
        }
        // The punctuation around a code is not part of it.
        for code in ["(XT-6578)", "XT-6578,", "v2.0.1?", "“abc123”.", "[E_312]:"] {
            assert!(is_a_code(code), "{code}");
        }
        // A bare name of a file is read as words; only a path is a code.
        for name in ["report.pdf", "ata_123.pdf", "(report123.pdf)."] {
            assert!(!is_a_code(name), "{name}");
        }
        for path in ["a/ata_123.pdf", "(/report.pdf),"] {
            assert!(is_a_code(path), "{path}");
        }
        // 4 to 32 characters.
        assert!(!is_a_code(&format!("a{}", "1".repeat(32))));
        assert!(is_a_code(&format!("a{}", "1".repeat(31))));
    }

    #[test]
    fn a_code_in_lower_case_is_a_code() {
        // SPEC-0010-R83.
        for code in ["xt-6578", "xt6578", "err-4031a", "notafiscal123"] {
            assert_eq!(
                code_rule(code, &[]),
                Some(QueryRule::IdentifierCode),
                "{code}"
            );
        }
    }

    #[test]
    fn a_year_glued_to_a_word_is_not_a_code() {
        // SPEC-0010-R83: only a run of exactly four digits from 1900 to 2099.
        for word in ["relatorio2024", "ata-1999", "plano2099_v2", "censo1900"] {
            assert!(!is_a_code(word), "{word}");
        }
        for code in ["serie1899", "lote2100", "nota20245", "fr-2024-1242"] {
            assert!(is_a_code(code), "{code}");
        }
    }

    #[test]
    fn a_date_joined_to_a_word_is_not_a_code() {
        // SPEC-0010-R83: the date is one concept of its own (R80).
        for word in ["ata_2024-03-15", "foto-1850-03-15", "2024-03-15_ata"] {
            assert!(!is_a_code(word), "{word}");
        }
        for code in [
            "ata_2024-03-15-778",
            "ata_2024-03-150",
            "img_20240315",
            "a12024-03-15",
        ] {
            assert!(is_a_code(code), "{code}");
        }
    }

    #[test]
    fn a_glued_name_is_not_a_code() {
        // SPEC-0010-R83: a small letter right before a capital one.
        for name in ["NotaFiscal123", "iPhone1234", "eSocial-2500"] {
            assert!(!is_a_code(name), "{name}");
        }
        for code in ["NOTAFISCAL123", "notafiscal123", "Nota123Fiscal"] {
            assert!(is_a_code(code), "{code}");
        }
    }

    #[test]
    fn a_path_is_a_code_when_it_ends_in_the_name_of_a_file() {
        // SPEC-0010-R83.
        for path in ["Reports/2024/annual.pdf", r"Reports\annual.PDF"] {
            assert_eq!(
                code_rule(path, &extensions()),
                Some(QueryRule::IdentifierPath),
                "{path}"
            );
        }
        for text in ["e/ou", "docs/plans", "docs/.pdf", "a.pdf/", "and/or.exe"] {
            assert_eq!(code_rule(text, &extensions()), None, "{text}");
        }
        assert_eq!(code_rule("Reports/annual.pdf", &[]), None);
    }

    #[test]
    fn filename_like_detection_matches_the_rule_table() {
        // SPEC-0010-R16: extension tokens, separators, camel and snake case.
        let extensions = extensions();
        let table: &[(&str, QueryRule)] = &[
            ("report.pdf", QueryRule::FilenameExtension),
            (".PDF", QueryRule::FilenameExtension),
            ("contracts/2024", QueryRule::FilenamePathSeparator),
            (r"contracts\2024", QueryRule::FilenamePathSeparator),
            ("annual_report", QueryRule::FilenameSnakeCase),
            ("ReportPdf", QueryRule::FilenameCamelCase),
            ("eBay", QueryRule::FilenameCamelCase),
        ];
        for (token, rule) in table {
            assert_eq!(filename_rule(token, &extensions), Some(*rule), "{token}");
        }
        // Every non-matching shape stays non-filename-like.
        for token in ["annual", "report", "2024", "renewal", "Renovacao"] {
            assert_eq!(filename_rule(token, &extensions), None, "{token}");
        }
    }

    #[test]
    fn extension_detection_needs_the_index_registry() {
        // P8: no hardcoded extension list; an unknown registry recognises none.
        assert_eq!(filename_rule("report.pdf", &[]), None);
        assert_eq!(
            filename_rule("report.pdf", &["pdf".to_string()]),
            Some(QueryRule::FilenameExtension)
        );
        assert!(is_known_item_pair("report", "pdf", &extensions()));
        assert!(!is_known_item_pair("report", "pdf", &[]));
        assert!(!is_known_item_pair("report", "pdf.", &extensions()));
    }

    #[test]
    fn query_class_assignment_table() {
        // SPEC-0010-R19: one fixture per class, first matching row wins.
        let rules = QueryClassRules::default();
        let identifier = [QueryRule::IdentifierUuid];
        let class = |input: ClassInput<'_>| classify(&input, &rules).0;

        assert_eq!(
            class(ClassInput {
                identifiers: &identifier,
                filename_like: false,
                known_item_shape: false,
                phrase_term_counts: &[],
                content_terms: 0,
            }),
            QueryClass::Identifier
        );
        // A filename-like query is navigational even with a phrase.
        assert_eq!(
            class(ClassInput {
                identifiers: &[],
                filename_like: true,
                known_item_shape: false,
                phrase_term_counts: &[3],
                content_terms: 1,
            }),
            QueryClass::Navigational
        );
        // A single short phrase reads navigational.
        assert_eq!(
            class(ClassInput {
                identifiers: &[],
                filename_like: false,
                known_item_shape: false,
                phrase_term_counts: &[3],
                content_terms: 0,
            }),
            QueryClass::Navigational
        );
        // Four content terms without identifier or filename shape is conceptual.
        assert_eq!(
            class(ClassInput {
                identifiers: &[],
                filename_like: false,
                known_item_shape: false,
                phrase_term_counts: &[],
                content_terms: 4,
            }),
            QueryClass::Conceptual
        );
        // Everything else is mixed.
        assert_eq!(
            class(ClassInput {
                identifiers: &[],
                filename_like: false,
                known_item_shape: false,
                phrase_term_counts: &[],
                content_terms: 3,
            }),
            QueryClass::Mixed
        );
        // A quoted phrase keeps an identifier-bearing query mixed when the
        // config says phrases win.
        assert_eq!(
            class(ClassInput {
                identifiers: &identifier,
                filename_like: false,
                known_item_shape: false,
                phrase_term_counts: &[5],
                content_terms: 9,
            }),
            QueryClass::Mixed
        );
        // The configured threshold moves the conceptual boundary.
        let strict = QueryClassRules {
            conceptual_min_terms: 2,
            ..QueryClassRules::default()
        };
        assert_eq!(
            classify(
                &ClassInput {
                    identifiers: &[],
                    filename_like: false,
                    known_item_shape: false,
                    phrase_term_counts: &[],
                    content_terms: 2,
                },
                &strict
            )
            .0,
            QueryClass::Conceptual
        );
    }

    #[test]
    fn class_rule_is_reported_with_the_class() {
        let rules = QueryClassRules::default();
        let (class, rule) = classify(
            &ClassInput {
                identifiers: &[],
                filename_like: false,
                known_item_shape: false,
                phrase_term_counts: &[],
                content_terms: 1,
            },
            &rules,
        );
        assert_eq!(class, QueryClass::Mixed);
        assert_eq!(rule, QueryRule::ClassMixed);
    }

    #[test]
    fn detection_never_panics_on_hostile_tokens() {
        // SPEC-0010-R21: total over arbitrary tokens.
        let extensions = extensions();
        let hostile = [
            "",
            "-",
            "@",
            ".",
            "..",
            "a@",
            "@b",
            "a@b@c",
            "8-4-4-4-12",
            "---------------------------------",
            "\u{0}\u{1}\u{2}",
            "🦀/🦀",
            "a_b_",
            "_a_b",
            "A1B2C3D4E5F6",
        ];
        for token in hostile {
            let _ = identifier_rule(token);
            let _ = filename_rule(token, &extensions);
            let _ = is_known_item_pair(token, token, &extensions);
        }
    }
}
