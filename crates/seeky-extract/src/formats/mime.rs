//! Shared RFC 2045/2046/2047/2557 MIME parsing and decoding helpers.
//!
//! Used by both [`crate::formats::mail`] (EML/MBOX) and [`crate::formats::html`]
//! (MHTML/MHTM). Transfer decoders (`base64`, `quoted-printable`) produce raw
//! bytes before charset decoding so non-UTF-8 payloads (ISO-8859-1 / Latin-1 /
//! Windows-1252) do not suffer premature `U+FFFD` replacement.

/// Split raw MIME headers from the body at the first blank line, unfolding
/// RFC 5322 folded header continuations (` ` or `\t`).
///
/// Returns `None` if `raw` is whitespace-only or contains a non-header line
/// before the blank separator.
pub(crate) fn split_headers(raw: &str) -> Option<(Vec<(String, String)>, &str)> {
    if raw.trim().is_empty() {
        return None;
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut offset = 0usize;
    let mut current: Option<(String, String)> = None;
    for line in raw.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        if trimmed.is_empty() {
            offset += line.len();
            if let Some((name, value)) = current.take() {
                headers.push((name, value.trim().to_string()));
            }
            return Some((headers, &raw[offset..]));
        }
        if trimmed.starts_with([' ', '\t']) {
            if let Some((_, value)) = current.as_mut() {
                value.push(' ');
                value.push_str(trimmed.trim());
            }
            offset += line.len();
            continue;
        }
        if let Some((name, value)) = current.take() {
            headers.push((name, value.trim().to_string()));
        }
        match trimmed.split_once(':') {
            Some((name, value)) if !name.trim().is_empty() => {
                current = Some((name.trim().to_ascii_lowercase(), value.to_string()));
            }
            _ => {
                // A line that is neither a header nor a continuation: malformed.
                return None;
            }
        }
        offset += line.len();
    }
    // No blank line: header-only message.
    if let Some((name, value)) = current.take() {
        headers.push((name, value.trim().to_string()));
    }
    Some((headers, ""))
}

/// Find the first header value matching lowercase `name`.
pub(crate) fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(candidate, _)| candidate == name)
        .map(|(_, value)| value.as_str())
}

/// Extract a parameter value (case-insensitive `name`) from a structured header
/// value such as `Content-Type` or `Content-Disposition`, supporting both quoted
/// and unquoted values.
pub(crate) fn param_value(header: &str, name: &str) -> Option<String> {
    let (_, mut rest) = header.split_once(';')?;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }
        let (segment, next) = split_semicolon_outside_quotes(rest);
        if let Some((key, raw_val)) = segment.split_once('=')
            && key.trim().eq_ignore_ascii_case(name)
        {
            let trimmed = raw_val.trim();
            let value = if let Some(after_quote) = trimmed.strip_prefix('"') {
                let end = after_quote.find('"').unwrap_or(after_quote.len());
                &after_quote[..end]
            } else {
                trimmed
            };
            return Some(value.to_string());
        }
        rest = next?;
    }
}

fn split_semicolon_outside_quotes(input: &str) -> (&str, Option<&str>) {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, byte) in input.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quotes && byte == b'\\' {
            escaped = true;
            continue;
        }
        if byte == b'"' {
            in_quotes = !in_quotes;
            continue;
        }
        if byte == b';' && !in_quotes {
            return (&input[..idx], Some(&input[idx + 1..]));
        }
    }
    (input, None)
}

/// Extract a non-empty MIME `boundary` parameter from a `Content-Type` header.
pub(crate) fn boundary_of(content_type: &str) -> Option<String> {
    param_value(content_type, "boundary").filter(|boundary| !boundary.is_empty())
}

/// Split a `multipart/*` body into raw part slices delimited by `--{boundary}`,
/// stopping at the closing `--{boundary}--` delimiter so any epilogue is ignored.
pub(crate) fn split_parts<'a>(body: &'a str, boundary: &str) -> Vec<&'a str> {
    if boundary.is_empty() {
        return Vec::new();
    }
    let marker = format!("--{boundary}");
    let mut parts: Vec<&'a str> = Vec::new();
    let mut start: Option<usize> = None;
    let mut offset = 0usize;
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_end();
        if let Some(after) = trimmed.strip_prefix(&marker) {
            if after == "--" {
                if let Some(previous) = start {
                    parts.push(&body[previous..offset]);
                }
                return parts;
            }
            if after.is_empty() {
                if let Some(previous) = start {
                    parts.push(&body[previous..offset]);
                }
                start = Some(offset + line.len());
            }
        }
        offset += line.len();
    }
    if let Some(previous) = start
        && previous < body.len()
    {
        parts.push(&body[previous..]);
    }
    parts
}

/// Decode a transfer-encoded body (`base64`, `quoted-printable`, or identity)
/// into raw bytes.
pub(crate) fn decode_transfer_bytes(body: &str, encoding: &str) -> Vec<u8> {
    let trimmed = encoding.trim();
    if trimmed.eq_ignore_ascii_case("base64") {
        decode_base64_bytes(body)
    } else if trimmed.eq_ignore_ascii_case("quoted-printable") {
        decode_quoted_printable_bytes(body)
    } else {
        body.as_bytes().to_vec()
    }
}

/// Decode a transfer-encoded UTF-8 body into a string.
pub(crate) fn decode_transfer(body: &str, encoding: &str) -> String {
    let trimmed = encoding.trim();
    if trimmed.eq_ignore_ascii_case("base64") {
        decode_base64(body)
    } else if trimmed.eq_ignore_ascii_case("quoted-printable") {
        decode_quoted_printable(body)
    } else {
        body.to_string()
    }
}

/// Decode base64, ignoring whitespace and stopping at the padding.
pub(crate) fn decode_base64_bytes(input: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for character in input.bytes() {
        let value = match character {
            b'A'..=b'Z' => character - b'A',
            b'a'..=b'z' => character - b'a' + 26,
            b'0'..=b'9' => character - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push(u8::try_from((buffer >> bits) & 0xFF).unwrap_or(0));
        }
    }
    bytes
}

/// Decode base64 as lossy UTF-8.
pub(crate) fn decode_base64(input: &str) -> String {
    let bytes = decode_base64_bytes(input);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Decode quoted-printable to raw bytes, dropping soft line breaks.
pub(crate) fn decode_quoted_printable_bytes(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'=' {
            out.push(bytes[index]);
            index += 1;
            continue;
        }
        // A soft break: "=" at the end of a line.
        if matches!(bytes.get(index + 1), Some(b'\n')) {
            index += 2;
            continue;
        }
        if matches!(bytes.get(index + 1), Some(b'\r'))
            && matches!(bytes.get(index + 2), Some(b'\n'))
        {
            index += 3;
            continue;
        }
        let high = bytes.get(index + 1).copied().map(hex_value);
        let low = bytes.get(index + 2).copied().map(hex_value);
        match (high, low) {
            (Some(high), Some(low)) if high < 16 && low < 16 => {
                out.push((high << 4) | low);
                index += 3;
            }
            _ => {
                out.push(b'=');
                index += 1;
            }
        }
    }
    out
}

/// Decode quoted-printable as lossy UTF-8.
pub(crate) fn decode_quoted_printable(input: &str) -> String {
    let bytes = decode_quoted_printable_bytes(input);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn hex_value(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => 255,
    }
}

/// Decode raw payload bytes into Unicode text according to the `charset`
/// parameter in `content_type` (UTF-8 default, ISO-8859-1 / Latin-1, or
/// Windows-1252).
pub(crate) fn decode_charset_bytes(content_type: &str, bytes: &[u8]) -> String {
    let charset = param_value(content_type, "charset")
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_default();
    decode_named_charset(&charset, bytes)
}

fn decode_named_charset(charset: &str, bytes: &[u8]) -> String {
    match charset {
        "iso-8859-1" | "iso_8859-1" | "latin1" | "latin-1" => {
            bytes.iter().map(|&byte| char::from(byte)).collect()
        }
        "windows-1252" | "cp1252" | "cp-1252" | "x-cp1252" => {
            bytes.iter().map(|&byte| win1252_char(byte)).collect()
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn win1252_char(byte: u8) -> char {
    const TABLE: [char; 32] = [
        '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}',
        '\u{017D}', '\u{008F}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}',
        '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}',
        '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
    ];
    if (0x80..=0x9F).contains(&byte) {
        TABLE[usize::from(byte - 0x80)]
    } else {
        char::from(byte)
    }
}

/// Decode RFC 2047 `=?charset?Q?...?=` and `=?charset?B?...?=` encoded words in
/// header values (such as `Subject`), preserving non-encoded text and falling
/// back safely on malformed tokens.
pub(crate) fn decode_rfc2047(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut prev_was_encoded = false;

    while let Some(start) = rest.find("=?") {
        let prefix = &rest[..start];
        if !prev_was_encoded || !prefix.trim().is_empty() {
            out.push_str(prefix);
        }
        let after_start = &rest[start + 2..];
        if let Some((decoded_word, consumed)) = parse_encoded_word(after_start) {
            out.push_str(&decoded_word);
            rest = &after_start[consumed..];
            prev_was_encoded = true;
        } else {
            out.push_str("=?");
            rest = after_start;
            prev_was_encoded = false;
        }
    }
    out.push_str(rest);
    out
}

fn parse_encoded_word(after_prefix: &str) -> Option<(String, usize)> {
    let charset_end = after_prefix.find('?')?;
    let charset = after_prefix[..charset_end].trim();
    if charset.is_empty() || charset.contains(char::is_whitespace) {
        return None;
    }
    let after_charset = &after_prefix[charset_end + 1..];
    let enc_end = after_charset.find('?')?;
    let encoding = &after_charset[..enc_end];
    if encoding.len() != 1 {
        return None;
    }
    let after_enc = &after_charset[enc_end + 1..];
    let text_end = after_enc.find("?=")?;
    let encoded_text = &after_enc[..text_end];
    if encoded_text.contains(char::is_whitespace) {
        return None;
    }
    let bytes = if encoding.eq_ignore_ascii_case("b") {
        decode_base64_bytes(encoded_text)
    } else if encoding.eq_ignore_ascii_case("q") {
        decode_rfc2047_q_bytes(encoded_text)
    } else {
        return None;
    };
    let charset_lower = charset.to_ascii_lowercase();
    let decoded = decode_named_charset(&charset_lower, &bytes);
    let consumed = charset_end + 1 + enc_end + 1 + text_end + 2;
    Some((decoded, consumed))
}

fn decode_rfc2047_q_bytes(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'_' => {
                out.push(b' ');
                index += 1;
            }
            b'=' => {
                let high = bytes.get(index + 1).copied().map(hex_value);
                let low = bytes.get(index + 2).copied().map(hex_value);
                match (high, low) {
                    (Some(high), Some(low)) if high < 16 && low < 16 => {
                        out.push((high << 4) | low);
                        index += 3;
                    }
                    _ => {
                        out.push(b'=');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_printable_utf8_and_latin1_decode_cleanly() {
        let utf8_bytes = decode_quoted_printable_bytes("Renova=C3=A7=C3=A3o=\r\n & caf=C3=A9");
        assert_eq!(
            decode_charset_bytes("text/html; charset=utf-8", &utf8_bytes),
            "Renovação & café"
        );

        let latin1_bytes = decode_quoted_printable_bytes("Renova=E7=E3o & caf=E9");
        let latin1 = decode_charset_bytes("text/html; charset=iso-8859-1", &latin1_bytes);
        assert_eq!(latin1, "Renovação & café");
        assert!(!latin1.contains('\u{FFFD}'));

        let win1252_bytes = decode_quoted_printable_bytes("Pre=E7o: =8010 =93ok=94");
        let win1252 = decode_charset_bytes("text/html; charset=windows-1252", &win1252_bytes);
        assert_eq!(win1252, "Preço: €10 \u{201C}ok\u{201D}");
    }

    #[test]
    fn base64_decodes_to_bytes_before_charset() {
        // "Renovação" in ISO-8859-1: R e n o v a 0xE7 0xE3 o -> base64 "UmVub3Zh5+Nv"
        let bytes = decode_base64_bytes("UmVub3Zh5+Nv");
        assert_eq!(bytes, b"Renova\xE7\xE3o");
        assert_eq!(
            decode_charset_bytes("text/plain; charset=latin1", &bytes),
            "Renovação"
        );
    }

    #[test]
    fn boundary_parser_handles_quoted_and_unquoted_params() {
        assert_eq!(
            boundary_of("multipart/related; type=\"text/html\"; boundary=\"----=_NextPart_01\""),
            Some("----=_NextPart_01".to_string())
        );
        assert_eq!(
            boundary_of("multipart/mixed; BOUNDARY=plain_boundary_42; charset=utf-8"),
            Some("plain_boundary_42".to_string())
        );
        assert_eq!(
            boundary_of("multipart/related; myboundary=wrong; boundary=\"right;semi\""),
            Some("right;semi".to_string())
        );
        assert_eq!(boundary_of("multipart/related; boundary=\"\""), None);
        assert_eq!(boundary_of("text/html; charset=utf-8"), None);
    }

    #[test]
    fn split_parts_ignores_epilogue_after_closing_boundary() {
        let body = "preamble\n--B\nContent-Type: text/html\n\n<p>One</p>\n--B--\nepilogue noise\n";
        let parts = split_parts(body, "B");
        assert_eq!(parts.len(), 1);
        assert!(parts[0].contains("<p>One</p>"));
        assert!(!parts[0].contains("epilogue"));
    }

    #[test]
    fn rfc2047_decodes_q_and_b_words_safely() {
        assert_eq!(
            decode_rfc2047("=?utf-8?Q?Relat=C3=B3rio_Anual?= 2026"),
            "Relatório Anual 2026"
        );
        assert_eq!(
            decode_rfc2047("=?utf-8?B?UmVub3Zhw6fDo28=?= =?iso-8859-1?Q?_&_caf=E9?="),
            "Renovação & café"
        );
        assert_eq!(decode_rfc2047("=?broken?Z?abc?="), "=?broken?Z?abc?=");
    }
}
