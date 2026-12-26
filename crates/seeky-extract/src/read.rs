//! Reading and decoding one input file inside its limits (SPEC-0008-R7, R34).
//!
//! The size cap is applied to the file's metadata *before* any read. Text
//! decoding uses a layered pipeline (ADR-0087):
//! 1. Explicit BOM (`UTF-16LE`, `UTF-16BE`, `UTF-8`).
//! 2. Bounded UTF-16-without-BOM prefix probe before the NUL-byte binary gate.
//! 3. Strict UTF-8 fast path (`std::str::from_utf8`) with zero detector cost.
//! 4. Bounded format-aware header hint probes (HTML, XML, LaTeX, coding cookies).
//! 5. Statistical fallback via `chardetng` + `encoding_rs` (`allow_utf8 = false`),
//!    also validating declared hints that produce replacement characters.
//! 6. Decoded C0/C1 control-character binary gate (`> 2%` → `ExtractError::Binary`).
//!
//! Nothing here logs or stores a path or document content (SPEC-0017).

use chardetng::EncodingDetector;
use encoding_rs::Encoding;
use seeky_core::{CancelToken, ExtractError, ExtractLimits};
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// Share of NUL bytes, or of decoded control characters, above which a file is
/// binary (SPEC-0008 §4.5).
pub(crate) const BINARY_NUL_RATIO_PERCENT: u64 = 2;

/// Maximum prefix scanned for format-declared charset headers (4 KiB).
const HINT_PROBE_MAX_BYTES: usize = 4096;

/// Maximum prefix fed to `chardetng` for statistical detection (64 KiB).
const DETECTOR_SAMPLE_MAX_BYTES: usize = 64 * 1024;

/// Format-specific charset header hint passed by text-class extractors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum EncodingHint {
    /// No format-specific header probe.
    #[default]
    None,
    /// HTML `<meta charset>`, `<meta http-equiv="Content-Type">`, or XHTML `<?xml encoding>`.
    Html,
    /// XML `<?xml ... encoding="..."?>` declaration.
    Xml,
    /// LaTeX `\usepackage[...]{inputenc}` or `% !TeX encoding = ...`.
    Latex,
    /// Source-code PEP 263 / Emacs / Vim coding cookie in the first 2 lines.
    Code,
}

/// One decoded text input.
#[derive(Debug)]
pub(crate) struct Decoded {
    /// Decoded text.
    pub text: String,
    /// Bytes read from the file.
    pub bytes_read: u64,
    /// Invalid sequences replaced with U+FFFD.
    pub lossy_replacements: u32,
}

/// Read a file's bytes without reading past its size cap.
pub(crate) fn read_bytes(
    path: &Path,
    limits: &ExtractLimits,
    cancel: &CancelToken,
) -> Result<Vec<u8>, ExtractError> {
    if cancel.is_cancelled() {
        return Err(ExtractError::Cancelled);
    }
    let file = File::open(path).map_err(|error| io_error(&error))?;
    let declared = file.metadata().map_err(|error| io_error(&error))?.len();
    if declared > limits.max_input_bytes {
        return Err(ExtractError::TooLarge {
            limit_bytes: limits.max_input_bytes,
        });
    }
    let mut bytes = Vec::with_capacity(usize::try_from(declared).unwrap_or(0));
    file.take(limits.max_input_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&error))?;
    let read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if read > limits.max_input_bytes {
        return Err(ExtractError::TooLarge {
            limit_bytes: limits.max_input_bytes,
        });
    }
    Ok(bytes)
}

/// Read at most `max_bytes` from the start of one file.
///
/// This is the PDF signature probe (ADR-0058 decision 6): it never buffers the
/// whole file, so a 259 MiB document costs only the prefix it asks for.
pub(crate) fn read_prefix(
    path: &Path,
    max_bytes: u64,
    cancel: &CancelToken,
) -> Result<Vec<u8>, ExtractError> {
    if cancel.is_cancelled() {
        return Err(ExtractError::Cancelled);
    }
    let file = File::open(path).map_err(|error| io_error(&error))?;
    let mut bytes = Vec::with_capacity(usize::try_from(max_bytes).unwrap_or(0));
    file.take(max_bytes)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&error))?;
    Ok(bytes)
}

/// Read at most `max_bytes` from the end of one file.
///
/// This is the bounded `/Encrypt` trailer hint for PDFs (ADR-0058 decision 6).
/// It is a hint, not the authority: when PDFium is available its typed load
/// error decides.
pub(crate) fn read_tail(
    path: &Path,
    max_bytes: u64,
    cancel: &CancelToken,
) -> Result<Vec<u8>, ExtractError> {
    if cancel.is_cancelled() {
        return Err(ExtractError::Cancelled);
    }
    let mut file = File::open(path).map_err(|error| io_error(&error))?;
    let length = file.metadata().map_err(|error| io_error(&error))?.len();
    let start = length.saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start))
        .map_err(|error| io_error(&error))?;
    let mut bytes = Vec::with_capacity(usize::try_from(length - start).unwrap_or(0));
    file.take(max_bytes)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&error))?;
    Ok(bytes)
}

/// Read, test, and decode one text file without a format-specific hint.
pub(crate) fn read_text(
    path: &Path,
    limits: &ExtractLimits,
    cancel: &CancelToken,
) -> Result<Decoded, ExtractError> {
    read_text_with_hint(path, limits, cancel, EncodingHint::None)
}

/// Read, test, and decode one text file with a format-specific encoding hint.
pub(crate) fn read_text_with_hint(
    path: &Path,
    limits: &ExtractLimits,
    cancel: &CancelToken,
    hint: EncodingHint,
) -> Result<Decoded, ExtractError> {
    let bytes = read_bytes(path, limits, cancel)?;
    decode_with_hint(&bytes, hint)
}

/// Test the raw bytes for binary content and decode them to Unicode without a
/// format-specific hint.
pub(crate) fn decode(bytes: &[u8]) -> Result<Decoded, ExtractError> {
    decode_with_hint(bytes, EncodingHint::None)
}

/// Test the raw bytes for binary content and decode them to Unicode using the
/// layered encoding-detection pipeline (SPEC-0008-R7, R34, ADR-0087).
pub(crate) fn decode_with_hint(bytes: &[u8], hint: EncodingHint) -> Result<Decoded, ExtractError> {
    let bytes_read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if bytes.is_empty() {
        return Ok(Decoded {
            text: String::new(),
            bytes_read,
            lossy_replacements: 0,
        });
    }

    // 1. Explicit UTF-16 BOMs are text declarations, not binary content.
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, u16::from_le_bytes, bytes_read, false);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, u16::from_be_bytes, bytes_read, false);
    }

    // Explicit UTF-8 BOM: honor UTF-8 (strict first, lossy with replacement
    // count if a few bytes are corrupt), still enforcing NUL and control gates.
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        check_nul_ratio(rest)?;
        let (text, lossy_replacements) = match std::str::from_utf8(rest) {
            Ok(valid) => (valid.to_owned(), 0),
            Err(_) => {
                let lossy = String::from_utf8_lossy(rest);
                let count = u32::try_from(lossy.matches('\u{FFFD}').count()).unwrap_or(u32::MAX);
                (lossy.into_owned(), count)
            }
        };
        check_control_ratio(&text)?;
        return Ok(Decoded {
            text,
            bytes_read,
            lossy_replacements,
        });
    }

    // 2. Bounded UTF-16-without-BOM prefix probe before the NUL-byte gate.
    if let Some(endian) = probe_utf16_without_bom(bytes) {
        let decode_unit = match endian {
            Utf16Endian::Le => u16::from_le_bytes,
            Utf16Endian::Be => u16::from_be_bytes,
        };
        return decode_utf16(bytes, decode_unit, bytes_read, true);
    }

    // Raw NUL-byte binary gate.
    check_nul_ratio(bytes)?;

    // 3. Strict UTF-8 fast path: zero detector / hint overhead for valid UTF-8.
    if let Ok(valid) = std::str::from_utf8(bytes) {
        check_control_ratio(valid)?;
        return Ok(Decoded {
            text: valid.to_owned(),
            bytes_read,
            lossy_replacements: 0,
        });
    }

    // 4. Format-aware header hint probe (first <= 4 KiB).
    let hinted = probe_header_hint(bytes, hint);

    // 5. Decode via hinted encoding and/or `chardetng` statistical fallback.
    //    If a declared hint produces replacement characters, run `chardetng`
    //    and pick whichever decoding yields strictly fewer replacements.
    let (text, lossy_replacements) = match hinted {
        Some(hint_enc) => {
            let (hint_cow, had_errors) = hint_enc.decode_without_bom_handling(bytes);
            if !had_errors {
                (hint_cow.into_owned(), 0)
            } else {
                let hint_replacements = count_replacements(&hint_cow);
                let guessed_enc = detect_statistical_encoding(bytes);
                if guessed_enc == hint_enc {
                    (hint_cow.into_owned(), hint_replacements)
                } else {
                    let (guess_cow, guess_errors) = guessed_enc.decode_without_bom_handling(bytes);
                    let guess_replacements = if guess_errors {
                        count_replacements(&guess_cow)
                    } else {
                        0
                    };
                    if guess_replacements < hint_replacements {
                        (guess_cow.into_owned(), guess_replacements)
                    } else {
                        (hint_cow.into_owned(), hint_replacements)
                    }
                }
            }
        }
        None => {
            let guessed_enc = detect_statistical_encoding(bytes);
            let (cow, had_errors) = guessed_enc.decode_without_bom_handling(bytes);
            let replacements = if had_errors {
                count_replacements(&cow)
            } else {
                0
            };
            (cow.into_owned(), replacements)
        }
    };

    // 6. Control-character binary gate on decoded text (C0 + C1 controls).
    check_control_ratio(&text)?;

    Ok(Decoded {
        text,
        bytes_read,
        lossy_replacements,
    })
}

fn check_nul_ratio(bytes: &[u8]) -> Result<(), ExtractError> {
    let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX).max(1);
    let nul = u64::try_from(bytes.iter().filter(|byte| **byte == 0).count()).unwrap_or(0);
    if nul.saturating_mul(100) > length.saturating_mul(BINARY_NUL_RATIO_PERCENT) {
        return Err(ExtractError::Binary);
    }
    Ok(())
}

fn check_control_ratio(text: &str) -> Result<(), ExtractError> {
    // Control characters are counted on the decoded text, never on the raw
    // bytes: 0x80..=0x9F are also the continuation bytes of printable
    // non-ASCII characters, so a raw range test calls Greek, Cyrillic, Arabic,
    // and Hebrew text binary. Decoding first keeps the guard (genuine control
    // characters and the C1 range, U+007F..=U+009F) without the false
    // positives.
    let mut characters = 0u64;
    let mut controls = 0u64;
    for character in text.chars() {
        characters = characters.saturating_add(1);
        if is_binary_control(character) {
            controls = controls.saturating_add(1);
        }
    }
    let characters = characters.max(1);
    if controls.saturating_mul(100) > characters.saturating_mul(BINARY_NUL_RATIO_PERCENT) {
        return Err(ExtractError::Binary);
    }
    Ok(())
}

fn count_replacements(text: &str) -> u32 {
    u32::try_from(text.matches('\u{FFFD}').count()).unwrap_or(u32::MAX)
}

fn detect_statistical_encoding(bytes: &[u8]) -> &'static Encoding {
    let mut detector = EncodingDetector::new();
    let sample_len = bytes.len().min(DETECTOR_SAMPLE_MAX_BYTES);
    let is_last = sample_len == bytes.len();
    detector.feed(&bytes[..sample_len], is_last);
    // Strict UTF-8 already failed on the fast path, so disallow UTF-8 here.
    detector.guess(None, false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Utf16Endian {
    Le,
    Be,
}

/// Detect UTF-16 LE/BE without a BOM by checking a bounded prefix for
/// alternating NUL high bytes paired with printable ASCII low bytes.
fn probe_utf16_without_bom(bytes: &[u8]) -> Option<Utf16Endian> {
    if bytes.len() < 4 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let sample_len = bytes.len().min(HINT_PROBE_MAX_BYTES) & !1;
    let pairs = sample_len / 2;
    if pairs < 2 {
        return None;
    }
    let mut le_zero_hi = 0usize;
    let mut le_ascii_lo = 0usize;
    let mut be_zero_hi = 0usize;
    let mut be_ascii_lo = 0usize;
    for pair in bytes[..sample_len].as_chunks::<2>().0 {
        let [b0, b1] = *pair;
        if b1 == 0 {
            le_zero_hi += 1;
            if is_utf16_ascii_text(b0) {
                le_ascii_lo += 1;
            }
        }
        if b0 == 0 {
            be_zero_hi += 1;
            if is_utf16_ascii_text(b1) {
                be_ascii_lo += 1;
            }
        }
    }
    // Require >= 80% alternating NULs paired with printable ASCII and no
    // all-NUL noise (since `is_utf16_ascii_text(0)` is false).
    let threshold = (pairs * 4).div_ceil(5);
    if le_zero_hi >= threshold && le_ascii_lo >= threshold && be_zero_hi * 5 < pairs {
        return Some(Utf16Endian::Le);
    }
    if be_zero_hi >= threshold && be_ascii_lo >= threshold && le_zero_hi * 5 < pairs {
        return Some(Utf16Endian::Be);
    }
    None
}

fn is_utf16_ascii_text(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\r' | 0x20..=0x7E)
}

/// Probe the first `<= 4 KiB` of `bytes` for a format-declared charset.
fn probe_header_hint(bytes: &[u8], hint: EncodingHint) -> Option<&'static Encoding> {
    let prefix = &bytes[..bytes.len().min(HINT_PROBE_MAX_BYTES)];
    let label = match hint {
        EncodingHint::None => return None,
        EncodingHint::Html => probe_html_charset(prefix).or_else(|| probe_xml_encoding(prefix)),
        EncodingHint::Xml => probe_xml_encoding(prefix),
        EncodingHint::Latex => probe_latex_encoding(prefix),
        EncodingHint::Code => probe_coding_cookie(prefix),
    }?;
    resolve_encoding_label(label)
}

fn resolve_encoding_label(raw: &str) -> Option<&'static Encoding> {
    let trimmed = raw.trim().trim_matches(|c| matches!(c, '"' | '\'' | ';'));
    if trimmed.is_empty() {
        return None;
    }
    // Normalize LaTeX / editor aliases not directly recognized by WHATWG labels.
    let mapped = match trimmed.to_ascii_lowercase().as_str() {
        "ansinew" | "cp1252" | "win1252" => "windows-1252",
        "latin1" | "iso-8859-1" | "iso8859-1" => "windows-1252",
        "latin9" | "iso8859-15" => "iso-8859-15",
        "latin2" | "iso8859-2" => "iso-8859-2",
        "latin5" | "iso8859-9" => "windows-1254",
        "applemac" | "mac" => "macintosh",
        "utf8" | "utf8x" => "utf-8",
        "cp1250" => "windows-1250",
        "cp1251" => "windows-1251",
        _ => trimmed,
    };
    Encoding::for_label(mapped.as_bytes())
}

/// ASCII-safe scan for `<meta charset="...">` or
/// `<meta http-equiv="Content-Type" content="...; charset=...">`.
fn probe_html_charset(prefix: &[u8]) -> Option<&str> {
    let lower: Vec<u8> = prefix.iter().map(u8::to_ascii_lowercase).collect();
    let mut pos = 0usize;
    while let Some(rel) = find_subslice(&lower[pos..], b"<meta") {
        let tag_start = pos + rel;
        let tag_end_rel = find_subslice(&lower[tag_start..], b">")?;
        let tag_end = tag_start + tag_end_rel;
        let tag_lower = &lower[tag_start..tag_end];
        let tag_orig = &prefix[tag_start..tag_end];
        if let Some(label) = extract_charset_attr(tag_lower, tag_orig) {
            return Some(label);
        }
        pos = tag_end + 1;
    }
    None
}

fn extract_charset_attr<'a>(tag_lower: &[u8], tag_orig: &'a [u8]) -> Option<&'a str> {
    let mut search_from = 0usize;
    while let Some(rel) = find_subslice(&tag_lower[search_from..], b"charset") {
        let idx = search_from + rel;
        let after = idx + b"charset".len();
        // Ensure `charset` is a token boundary (not e.g. `mycharset`).
        if idx > 0 && tag_lower[idx - 1].is_ascii_alphanumeric() {
            search_from = after;
            continue;
        }
        let mut cursor = skip_ascii_ws(tag_lower, after);
        if tag_lower.get(cursor) != Some(&b'=') {
            search_from = after;
            continue;
        }
        cursor = skip_ascii_ws(tag_lower, cursor + 1);
        let quote = match tag_lower.get(cursor).copied() {
            Some(q @ (b'"' | b'\'')) => {
                cursor += 1;
                Some(q)
            }
            _ => None,
        };
        let value_start = cursor;
        while cursor < tag_orig.len() {
            let b = tag_orig[cursor];
            if let Some(q) = quote {
                if b == q || b == b';' {
                    break;
                }
            } else if b.is_ascii_whitespace() || matches!(b, b';' | b'"' | b'\'' | b'>' | b'/') {
                break;
            }
            cursor += 1;
        }
        if cursor > value_start
            && let Ok(label) = std::str::from_utf8(&tag_orig[value_start..cursor])
        {
            return Some(label);
        }
        search_from = cursor;
    }
    None
}

/// ASCII-safe scan for `<?xml ... encoding="..."?>`.
fn probe_xml_encoding(prefix: &[u8]) -> Option<&str> {
    let lower: Vec<u8> = prefix.iter().map(u8::to_ascii_lowercase).collect();
    let start = find_subslice(&lower, b"<?xml")?;
    let end = start + find_subslice(&lower[start..], b"?>")?;
    let decl_lower = &lower[start..end];
    let decl_orig = &prefix[start..end];
    let enc_idx = find_subslice(decl_lower, b"encoding")?;
    let mut cursor = skip_ascii_ws(decl_lower, enc_idx + b"encoding".len());
    if decl_lower.get(cursor) != Some(&b'=') {
        return None;
    }
    cursor = skip_ascii_ws(decl_lower, cursor + 1);
    let quote = match decl_orig.get(cursor).copied() {
        Some(q @ (b'"' | b'\'')) => {
            cursor += 1;
            q
        }
        _ => return None,
    };
    let value_start = cursor;
    while cursor < decl_orig.len() && decl_orig[cursor] != quote {
        cursor += 1;
    }
    if cursor > value_start {
        std::str::from_utf8(&decl_orig[value_start..cursor]).ok()
    } else {
        None
    }
}

/// ASCII-safe scan for LaTeX `% !TeX encoding = <label>` magic comments or
/// `\usepackage[<opt>]{inputenc}` declarations.
fn probe_latex_encoding(prefix: &[u8]) -> Option<&str> {
    let mut usepackage_label: Option<&str> = None;
    for raw_line in prefix.split(|b| *b == b'\n') {
        let trimmed = trim_ascii_ws(raw_line);
        // Magic comment: `% !TeX encoding = <label>` (case-insensitive).
        if let Some(after_pct) = trimmed.strip_prefix(b"%") {
            let after_ws = trim_ascii_ws(after_pct);
            if let Some(after_bang) = after_ws.strip_prefix(b"!") {
                let lower: Vec<u8> = after_bang.iter().map(u8::to_ascii_lowercase).collect();
                if let Some(enc_pos) = find_subslice(&lower, b"encoding") {
                    let mut cursor = skip_ascii_ws(&lower, enc_pos + b"encoding".len());
                    if matches!(lower.get(cursor), Some(b'=' | b':')) {
                        cursor = skip_ascii_ws(&lower, cursor + 1);
                        let value_start = cursor;
                        while cursor < after_bang.len()
                            && is_encoding_label_byte(after_bang[cursor])
                        {
                            cursor += 1;
                        }
                        if cursor > value_start
                            && let Ok(label) = std::str::from_utf8(&after_bang[value_start..cursor])
                        {
                            // Magic comment takes priority over `\usepackage`.
                            return Some(label);
                        }
                    }
                }
            }
            // Ignore ordinary commented lines for `\usepackage`.
            continue;
        }

        // Strip trailing `%` comments before looking for `\usepackage[...]{inputenc}`.
        let code_part = match trimmed.iter().position(|b| *b == b'%') {
            Some(pct) => &trimmed[..pct],
            None => trimmed,
        };
        if let Some(idx) = find_subslice(code_part, b"\\usepackage") {
            let rest = &code_part[idx + b"\\usepackage".len()..];
            let cursor = skip_ascii_ws(rest, 0);
            if rest.get(cursor) == Some(&b'[')
                && let Some(close_bracket) = rest[cursor + 1..].iter().position(|b| *b == b']')
            {
                let opt_bytes = &rest[cursor + 1..cursor + 1 + close_bracket];
                let after_bracket = skip_ascii_ws(rest, cursor + 1 + close_bracket + 1);
                if rest[after_bracket..].starts_with(b"{inputenc}")
                    && let Ok(opts) = std::str::from_utf8(opt_bytes)
                {
                    // Pick the last recognized option in comma-separated list.
                    for opt in opts.split(',').map(str::trim) {
                        if resolve_encoding_label(opt).is_some() {
                            usepackage_label = Some(opt);
                        }
                    }
                }
            }
        }
    }
    usepackage_label
}

/// ASCII-safe scan for PEP 263 / Emacs / Vim coding cookies in the first 2 lines:
/// `coding[:=]\s*([-\w.]+)`.
fn probe_coding_cookie(prefix: &[u8]) -> Option<&str> {
    for raw_line in prefix.split(|b| *b == b'\n').take(2) {
        let lower: Vec<u8> = raw_line.iter().map(u8::to_ascii_lowercase).collect();
        let mut search_from = 0usize;
        while let Some(rel) = find_subslice(&lower[search_from..], b"coding") {
            let idx = search_from + rel;
            let after = idx + b"coding".len();
            if matches!(lower.get(after), Some(b':' | b'=')) {
                let mut cursor = skip_ascii_ws(&lower, after + 1);
                let value_start = cursor;
                while cursor < raw_line.len() && is_encoding_label_byte(raw_line[cursor]) {
                    cursor += 1;
                }
                if cursor > value_start
                    && let Ok(label) = std::str::from_utf8(&raw_line[value_start..cursor])
                    && resolve_encoding_label(label).is_some()
                {
                    return Some(label);
                }
            }
            search_from = after;
        }
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn skip_ascii_ws(bytes: &[u8], mut cursor: usize) -> usize {
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    cursor
}

fn trim_ascii_ws(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    &bytes[start..end]
}

fn is_encoding_label_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
}

/// A decoded control character that marks binary content; tab, newline,
/// carriage return, and form feed are text layout, not binary markers.
fn is_binary_control(character: char) -> bool {
    character.is_control() && !matches!(character, '\t' | '\n' | '\r' | '\x0C')
}

fn decode_utf16(
    bytes: &[u8],
    decode: fn([u8; 2]) -> u16,
    bytes_read: u64,
    enforce_control_gate: bool,
) -> Result<Decoded, ExtractError> {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        units.push(decode(*pair));
    }
    let mut replacements = 0u32;
    let mut text = String::with_capacity(units.len());
    for decoded in char::decode_utf16(units) {
        match decoded {
            Ok(character) => text.push(character),
            Err(_) => {
                replacements = replacements.saturating_add(1);
                text.push('\u{FFFD}');
            }
        }
    }
    if enforce_control_gate {
        check_control_ratio(&text)?;
    }
    Ok(Decoded {
        text,
        bytes_read,
        lossy_replacements: replacements,
    })
}

/// Map an I/O error to the typed variant without its message or path.
pub(crate) fn io_error(error: &std::io::Error) -> ExtractError {
    ExtractError::Io { kind: error.kind() }
}

/// What a reader found, or `None` when the content is not what it expected.
///
/// # Errors
///
/// The system could not read the file. That says nothing about its content, and the
/// next try may work (SPEC-0008 §5.9).
pub(crate) fn readable<T, E>(result: Result<T, E>) -> Result<Option<T>, ExtractError>
where
    E: std::error::Error + 'static,
{
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) => system_error(&error).map_or(Ok(None), |error| Err(io_error(error))),
    }
}

/// The error of the system behind the error of a library, if there is one.
pub(crate) fn system_error<'a>(
    error: &'a (dyn std::error::Error + 'static),
) -> Option<&'a std::io::Error> {
    let mut next = Some(error);
    while let Some(error) = next {
        let found = error.downcast_ref::<std::io::Error>().or_else(|| {
            let shared = error.downcast_ref::<std::sync::Arc<std::io::Error>>();
            shared.map(AsRef::as_ref)
        });
        if let Some(found) = found.filter(|found| found.raw_os_error().is_some()) {
            return Some(found);
        }
        next = error.source();
    }
    None
}

/// A document whose library reads the file block by block while the document is
/// used.
///
/// PDFium takes a block that could not be read for missing content: the page
/// comes out empty or broken, and nothing says that the file was the reason.
/// So the reader notes it, and nothing read by then counts as content.
pub(crate) struct OpenDocument<D> {
    document: D,
    failed: ReadFailure,
}

/// Why the first read that failed did so.
type ReadFailure = Arc<OnceLock<ErrorKind>>;

impl<D> OpenDocument<D> {
    /// Let a library open the document of `file`.
    ///
    /// # Errors
    ///
    /// Why the file could not be read.
    pub(crate) fn load<R, E>(
        file: R,
        load: impl FnOnce(NotingReader<R>) -> Result<D, E>,
    ) -> Result<Result<Self, E>, ErrorKind> {
        let failed = ReadFailure::default();
        let loaded = load(NotingReader {
            file,
            failed: Arc::clone(&failed),
        });
        match failed.get() {
            Some(kind) => Err(*kind),
            None => Ok(loaded.map(|document| Self { document, failed })),
        }
    }

    /// What `read` finds in the document.
    ///
    /// # Errors
    ///
    /// Why the file could not be read, now or earlier. The open file may be of no
    /// use any more, so the document has to be opened again.
    pub(crate) fn read<T>(&self, read: impl FnOnce(&D) -> T) -> Result<T, ErrorKind> {
        let found = read(&self.document);
        self.failed.get().map_or(Ok(found), |kind| Err(*kind))
    }
}

/// The file of an [`OpenDocument`], in the hands of its library.
pub(crate) struct NotingReader<R> {
    file: R,
    failed: ReadFailure,
}

impl<R> NotingReader<R> {
    fn note<T>(&self, result: std::io::Result<T>) -> std::io::Result<T> {
        result.inspect_err(|error| {
            let _ = self.failed.set(error.kind());
        })
    }
}

impl<R: Read> Read for NotingReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.file.read(buffer);
        self.note(read)
    }
}

impl<R: Seek> Seek for NotingReader<R> {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        let found = self.file.seek(position);
        self.note(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The library for XML passes an error of the system on like this.
    #[derive(Debug, thiserror::Error)]
    #[error("reader")]
    struct Shared(#[source] std::sync::Arc<std::io::Error>);

    // SPEC-0008 §5.9: a library wraps an error of the system in one of its own.
    #[test]
    fn a_system_error_is_found_behind_the_error_of_a_library() {
        let read = |error: std::io::Error| readable::<(), _>(Err(Shared(error.into())));
        let system = read(std::io::Error::from_raw_os_error(5));
        assert!(matches!(system, Err(ExtractError::Io { .. })), "{system:?}");
        // The file was read, and ends too early.
        assert_eq!(read(std::io::ErrorKind::UnexpectedEof.into()), Ok(None));
    }

    /// A file whose disk goes away after some blocks.
    struct Blocks(u32);

    impl Read for Blocks {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.0 = self.0.checked_sub(1).ok_or(ErrorKind::NotConnected)?;
            Ok(buffer.len())
        }
    }

    impl Seek for Blocks {
        fn seek(&mut self, _position: SeekFrom) -> std::io::Result<u64> {
            Err(ErrorKind::NotConnected.into())
        }
    }

    // SPEC-0008 §5.9: PDFium takes a block that it cannot read for missing content.
    #[test]
    fn what_a_library_finds_after_a_failed_read_is_not_the_content() {
        // Like PDFium, this library does not tell that a read failed.
        let block = |file: &std::cell::RefCell<NotingReader<Blocks>>| {
            file.borrow_mut().read(&mut [0; 4]).unwrap_or(0)
        };
        let open = |blocks| {
            OpenDocument::load(Blocks(blocks), |file| {
                let file = std::cell::RefCell::new(file);
                block(&file);
                Ok::<_, ()>(file)
            })
        };
        let gone = Err(ErrorKind::NotConnected);

        assert_eq!(open(0).map(|_| ()), gone);
        let document = open(2).expect("the file opens").expect("so does the text");
        assert_eq!(document.read(block), Ok(4));
        assert_eq!(document.read(block), gone.map(|()| 0));
        // The open file stays of no use, even if the disk is back.
        assert_eq!(document.read(|_| ()), gone);

        // The way to a block can fail too.
        let document = open(2).expect("the file opens").expect("so does the text");
        let seek = |file: &std::cell::RefCell<NotingReader<Blocks>>| {
            let _ = file.borrow_mut().seek(SeekFrom::Start(0));
        };
        assert_eq!(document.read(seek), gone);
    }

    // SPEC-0008-R7: a file over the cap is refused before it is read.
    #[test]
    fn oversized_file_is_skipped_before_reading_past_the_cap() {
        let directory = std::env::temp_dir().join(format!("seeky-cap-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join("big.txt");
        std::fs::write(&path, "0123456789").expect("write");
        let limits = ExtractLimits {
            max_input_bytes: 4,
            ..ExtractLimits::default()
        };
        let error = read_bytes(&path, &limits, &CancelToken::new()).expect_err("too large");
        assert_eq!(error, ExtractError::TooLarge { limit_bytes: 4 });
        let _ = std::fs::remove_dir_all(&directory);
    }

    // SPEC-0008-R7: NUL-heavy content never becomes text.
    #[test]
    fn binary_content_is_rejected_not_lossily_decoded() {
        let bytes = [0u8, 1, 2, 3, 0, 4, 5, 6, 0, 7];
        assert_eq!(decode(&bytes).err(), Some(ExtractError::Binary));
    }

    // SPEC-0008-R7: a few genuinely unmappable bytes in a UTF-8-declared file
    // still decode lossily, with the replacement count recorded.
    #[test]
    fn mostly_text_with_few_bad_bytes_is_decoded_and_counted() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend(std::iter::repeat_n(b'a', 100));
        bytes.extend_from_slice(&[0xFF, 0xFE, 0xFF]);
        let decoded = decode(&bytes).expect("text");
        assert!(decoded.text.starts_with("aaa"));
        assert_eq!(
            decoded.lossy_replacements, 3,
            "one per replacement character"
        );
    }

    // SPEC-0008-R34: valid UTF-8 takes the fast path with zero replacements.
    #[test]
    fn valid_utf8_takes_zero_replacement_fast_path() {
        let sample = "Física em Brasília: aprovação do capítulo e apêndice — título quântico.";
        let decoded = decode_with_hint(sample.as_bytes(), EncodingHint::Latex).expect("utf8");
        assert_eq!(decoded.text, sample);
        assert_eq!(decoded.lossy_replacements, 0);
    }

    // SPEC-0008-R34: Windows-1252 / ISO-8859-1 Portuguese LaTeX decodes without U+FFFD.
    #[test]
    fn windows1252_portuguese_latex_decodes_accents_without_replacements() {
        let expected = "\\documentclass{article}\n\
            \\title{Física em Brasília: Aprovação do Capítulo}\n\
            \\begin{document}\n\
            Apêndice sobre sistemas elétricos e quânticos — título revisado.\n\
            \\end{document}\n";
        let (encoded, _, had_errors) = encoding_rs::WINDOWS_1252.encode(expected);
        assert!(!had_errors);
        let decoded = decode_with_hint(&encoded, EncodingHint::Latex).expect("windows-1252");
        assert_eq!(decoded.lossy_replacements, 0);
        assert_eq!(decoded.text, expected);
        assert!(!decoded.text.contains('\u{FFFD}'));
    }

    // SPEC-0008-R34: LaTeX `\usepackage[...]{inputenc}` and `% !TeX encoding = ...` hints.
    #[test]
    fn latex_inputenc_and_magic_comment_hints_select_declared_encoding() {
        let expected_inputenc =
            "\\usepackage[latin9]{inputenc}\nPreço: 10€ - Física e Aprovação.\n";
        let (enc_l9, _, err_l9) = encoding_rs::ISO_8859_15.encode(expected_inputenc);
        assert!(!err_l9);
        let decoded_l9 = decode_with_hint(&enc_l9, EncodingHint::Latex).expect("latin9");
        assert_eq!(decoded_l9.lossy_replacements, 0);
        assert_eq!(decoded_l9.text, expected_inputenc);

        let expected_magic = "% !TeX encoding = windows-1251\n\\section{Физика и математика}\n";
        let (enc_1251, _, err_1251) = encoding_rs::WINDOWS_1251.encode(expected_magic);
        assert!(!err_1251);
        let decoded_1251 = decode_with_hint(&enc_1251, EncodingHint::Latex).expect("cp1251");
        assert_eq!(decoded_1251.lossy_replacements, 0);
        assert_eq!(decoded_1251.text, expected_magic);
    }

    // SPEC-0008-R34: HTML `<meta charset>` and XML `encoding` hints decode legacy pages.
    #[test]
    fn html_meta_charset_and_xml_encoding_hints_decode_legacy_pages() {
        let html = "<!doctype html><html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1252\"></head><body><h1>Física em Brasília</h1><p>Aprovação do capítulo.</p></body></html>";
        let (html_bytes, _, err_h) = encoding_rs::WINDOWS_1252.encode(html);
        assert!(!err_h);
        let decoded_html = decode_with_hint(&html_bytes, EncodingHint::Html).expect("html");
        assert_eq!(decoded_html.lossy_replacements, 0);
        assert_eq!(decoded_html.text, html);

        let xml = "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><doc><title>Capítulo Quântico</title></doc>";
        let (xml_bytes, _, err_x) = encoding_rs::WINDOWS_1252.encode(xml);
        assert!(!err_x);
        let decoded_xml = decode_with_hint(&xml_bytes, EncodingHint::Xml).expect("xml");
        assert_eq!(decoded_xml.lossy_replacements, 0);
        assert_eq!(decoded_xml.text, xml);
    }

    // SPEC-0008-R34: multilingual legacy encodings (Shift-JIS, GB18030, Windows-1251).
    #[test]
    fn multilingual_legacy_encodings_shift_jis_gb18030_windows1251_decode_cleanly() {
        let cases: &[(&'static Encoding, &str)] = &[
            (
                encoding_rs::SHIFT_JIS,
                "日本語の検索エンジンのテスト文書です。物理と量子力学の概要を確認します。",
            ),
            (
                encoding_rs::GB18030,
                "这是中文全文检索测试文档，包含物理学与量子计算的章节和附录内容。",
            ),
            (
                encoding_rs::WINDOWS_1251,
                "Это тестовый документ по физике и квантовой механике для локального поиска.",
            ),
        ];
        for (enc, expected) in cases {
            let (bytes, _, had_errors) = enc.encode(expected);
            assert!(!had_errors, "encode failed for {}", enc.name());
            let decoded = decode(&bytes).expect("legacy multilingual");
            assert_eq!(decoded.lossy_replacements, 0, "encoding {}", enc.name());
            assert_eq!(decoded.text, *expected, "encoding {}", enc.name());
        }
    }

    // SPEC-0008-R34: a wrong declared charset (e.g. UTF-8 meta on Windows-1252 bytes)
    // falls back to the statistical detector and picks fewer replacements.
    #[test]
    fn wrong_declared_charset_falls_back_to_statistical_detector() {
        let html = "<html><head><meta charset=\"utf-8\"></head><body>Física em Brasília: Aprovação do Capítulo e Apêndice.</body></html>";
        let (win1252_bytes, _, had_errors) = encoding_rs::WINDOWS_1252.encode(html);
        assert!(!had_errors);
        let decoded = decode_with_hint(&win1252_bytes, EncodingHint::Html).expect("fallback");
        assert_eq!(decoded.lossy_replacements, 0);
        assert_eq!(decoded.text, html);
    }

    // SPEC-0008-R34: UTF-16 without BOM decodes while binary NUL payloads remain rejected.
    #[test]
    fn utf16_without_bom_decodes_while_binary_nuls_remain_rejected() {
        let text = "Hello Seeky UTF-16 without BOM!\nSecond line.\n";
        let le_bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be_bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();

        let decoded_le = decode(&le_bytes).expect("utf16le no bom");
        assert_eq!(decoded_le.text, text);
        assert_eq!(decoded_le.lossy_replacements, 0);

        let decoded_be = decode(&be_bytes).expect("utf16be no bom");
        assert_eq!(decoded_be.text, text);
        assert_eq!(decoded_be.lossy_replacements, 0);

        // Binary payloads with NULs must still be rejected.
        let mut elf_like = vec![0x7F, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        elf_like.extend_from_slice(&[0x00, 0x01, 0x02, 0x00, 0x03, 0x00, 0x04, 0x05]);
        assert_eq!(decode(&elf_like).err(), Some(ExtractError::Binary));
    }

    // SPEC-0008-R34 / R7: malformed and random binary bytes never panic and
    // random binary payloads are rejected as Binary.
    #[test]
    fn malformed_and_random_bytes_never_panic_and_reject_binary() {
        // Deterministic LCG generating binary payloads of varying lengths.
        let mut seed: u64 = 0x5EED_C0DE_1234_5678;
        let mut next_byte = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 56) as u8
        };

        // 1. Uniform random bytes (with and without NULs) of length 256..1024
        //    must never panic and must be rejected as Binary.
        for trial in 0..32 {
            let len = 256 + trial * 16;
            let raw: Vec<u8> = (0..len).map(|_| next_byte()).collect();
            assert_eq!(
                decode_with_hint(&raw, EncodingHint::Html).err(),
                Some(ExtractError::Binary),
                "random payload {trial} must be rejected as Binary"
            );

            // Even with all NULs removed, C0/C1 control characters exceed 2%.
            let no_nuls: Vec<u8> = raw
                .into_iter()
                .map(|b| if b == 0 { 1 } else { b })
                .collect();
            assert_eq!(
                decode_with_hint(&no_nuls, EncodingHint::Latex).err(),
                Some(ExtractError::Binary),
                "non-NUL random payload {trial} must be rejected as Binary"
            );
        }

        // 2. Short arbitrary/truncated sequences across every hint must never panic.
        for hint in [
            EncodingHint::None,
            EncodingHint::Html,
            EncodingHint::Xml,
            EncodingHint::Latex,
            EncodingHint::Code,
        ] {
            for len in 0..=16 {
                let bytes: Vec<u8> = (0..len).map(|_| next_byte()).collect();
                let _ = decode_with_hint(&bytes, hint);
            }
        }
    }

    // SPEC-0008-R34: 1 MiB valid UTF-8 and 1 MiB Windows-1252 decode cleanly
    // with zero replacements.
    #[test]
    fn one_mib_utf8_and_legacy_files_decode_cleanly() {
        let line = "Física em Brasília: aprovação do capítulo e apêndice sobre sistemas elétricos e quânticos.\n";
        let repeat = (1024 * 1024) / line.len() + 1;
        let expected: String = line.repeat(repeat);
        let utf8 = decode_with_hint(expected.as_bytes(), EncodingHint::Latex).expect("1 MiB utf8");
        assert_eq!(utf8.lossy_replacements, 0);
        assert_eq!(utf8.text.len(), expected.len());

        let (win1252, _, had_errors) = encoding_rs::WINDOWS_1252.encode(&expected);
        assert!(!had_errors);
        let legacy = decode_with_hint(&win1252, EncodingHint::None).expect("1 MiB win1252");
        assert_eq!(legacy.lossy_replacements, 0);
        assert_eq!(legacy.text.len(), expected.len());
    }

    // Microbenchmark for ADR-0087 / S2.3: run with
    // `cargo test -p seeky-extract --release --lib decode_latency_microbenchmark -- --ignored --nocapture`
    #[test]
    #[ignore = "microbenchmark; run in release mode with --ignored --nocapture"]
    #[allow(clippy::print_stderr)]
    fn decode_latency_microbenchmark() {
        use std::hint::black_box;
        use std::time::Instant;

        let line = "Física em Brasília: aprovação do capítulo e apêndice sobre sistemas elétricos e quânticos.\n";
        let repeat = (1024 * 1024) / line.len() + 1;
        let expected: String = line.repeat(repeat);
        let utf8_bytes = expected.as_bytes();
        let (win1252_bytes, _, _) = encoding_rs::WINDOWS_1252.encode(&expected);
        let mut latex_src = String::from("\\usepackage[latin1]{inputenc}\n");
        latex_src.push_str(&expected);
        let (latex_bytes, _, _) = encoding_rs::WINDOWS_1252.encode(&latex_src);

        const ITERS: u32 = 25;

        let t0 = Instant::now();
        for _ in 0..ITERS {
            let out = decode_with_hint(black_box(utf8_bytes), EncodingHint::Latex).expect("utf8");
            black_box(out.text.len());
        }
        let utf8_ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        let t1 = Instant::now();
        for _ in 0..ITERS {
            let out =
                decode_with_hint(black_box(&latex_bytes), EncodingHint::Latex).expect("latex hint");
            black_box(out.text.len());
        }
        let hinted_ms = t1.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        let t2 = Instant::now();
        for _ in 0..ITERS {
            let out =
                decode_with_hint(black_box(&win1252_bytes), EncodingHint::None).expect("chardetng");
            black_box(out.text.len());
        }
        let chardet_ms = t2.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        eprintln!(
            "decode_latency_microbenchmark (1 MiB, mean of {ITERS} runs): \
             utf8_fast_path={utf8_ms:.3} ms, \
             win1252_latex_hint={hinted_ms:.3} ms, \
             win1252_chardetng={chardet_ms:.3} ms"
        );
        // Sanity bound: 1 MiB decode stays well under 50 ms even on slow CPUs.
        assert!(utf8_ms < 50.0, "utf8 fast path too slow: {utf8_ms:.3} ms");
        assert!(
            chardet_ms < 50.0,
            "1 MiB legacy decode too slow: {chardet_ms:.3} ms"
        );
    }

    // SPEC-0008-R7: control characters are decided on the decoded characters,
    // so a non-Latin script's continuation bytes never make it binary.
    #[test]
    fn non_latin_utf8_is_text_not_binary() {
        let samples = [
            "Το γράψιμο είναι μια μικρή δοκιμή για την αναζήτηση κειμένου.",
            "Это короткий проверочный текст на русском языке.",
            "هَذِهِ فِقْرَةٌ قَصِيرَةٌ مَكْتُوبَةٌ بِلُغَةِ الْعَرَبِيَّةِ، وَهِيَ مَخْصُوصَةٌ لِلِاخْتِبَارِ فَقَطْ.",
        ];
        for sample in samples {
            let decoded = decode(sample.as_bytes())
                .unwrap_or_else(|error| panic!("{sample:?} must decode as text, got {error:?}"));
            assert_eq!(decoded.text, sample);
            assert_eq!(decoded.lossy_replacements, 0);
        }
    }

    // SPEC-0008-R7: NULs and raw control bytes still mark a file binary, with
    // or without invalid UTF-8 beside them.
    #[test]
    fn nul_and_control_bytes_still_mark_binary() {
        assert_eq!(decode(&[0x00; 32]).err(), Some(ExtractError::Binary));
        let mut bytes = vec![b'a'; 64];
        bytes.extend_from_slice(&[0x01, 0x02, 0x03, 0x0B]);
        bytes.extend_from_slice(&[0xFF, 0xFE, 0x80, 0x9F].repeat(8));
        assert_eq!(decode(&bytes).err(), Some(ExtractError::Binary));
    }

    #[test]
    fn utf8_bom_is_stripped() {
        let decoded = decode(&[0xEF, 0xBB, 0xBF, b'h', b'i']).expect("text");
        assert_eq!(decoded.text, "hi");
    }

    #[test]
    fn utf16_bom_is_decoded() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "hi".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let decoded = decode(&bytes).expect("text");
        assert_eq!(decoded.text, "hi");
    }

    // SPEC-0008-R27: the PDF probe reads a bounded prefix and tail, never the
    // whole file.
    #[test]
    fn pdf_probe_reads_only_a_bounded_prefix_and_tail() {
        let directory = std::env::temp_dir().join(format!("seeky-probe-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join("large.pdf");
        let mut file = std::fs::File::create(&path).expect("create");
        file.set_len(16 * 1024 * 1024).expect("sparse length");
        use std::io::{Seek, SeekFrom, Write};
        file.seek(SeekFrom::Start(0)).expect("start");
        file.write_all(b"%PDF-1.7\n").expect("header");
        file.seek(SeekFrom::End(-32)).expect("tail");
        file.write_all(b"trailer << /Encrypt >> %%EOF\n")
            .expect("tail marker");
        drop(file);

        let cancel = CancelToken::new();
        let header = read_prefix(&path, 8, &cancel).expect("prefix");
        assert_eq!(header, b"%PDF-1.7");
        let tail = read_tail(&path, 64, &cancel).expect("tail");
        assert!(tail.windows(b"/Encrypt".len()).any(|w| w == b"/Encrypt"));
        assert_eq!(tail.len(), 64);

        let _ = std::fs::remove_dir_all(&directory);
    }
}
