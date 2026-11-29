//! EML and MBOX messages (SPEC-0008 §5.2, §7 Q8, Appendix B).
//!
//! `Subject`, `From`, `To`, and `Date` are one `MessageHeader` block; the body
//! prefers `text/plain` and converts `text/html` through the HTML rules; an
//! attachment is never opened. MBOX splits at `From ` records, and a malformed
//! record is counted while the rest of the file continues (SPEC-0008-R4).

use crate::blocks::Builder;
use crate::formats::html::build_html;
use crate::read::read_text;
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor, ParseStage,
};

/// The EML and MBOX extractor.
pub(crate) struct MailExtractor {
    /// Format this instance was registered under.
    pub format: DocumentFormat,
}

impl Extractor for MailExtractor {
    fn format(&self) -> DocumentFormat {
        self.format
    }

    fn supports(&self, format: DocumentFormat) -> bool {
        matches!(format, DocumentFormat::Eml | DocumentFormat::Mbox)
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let decoded = read_text(input.path, limits, cancel)?;
        let mut builder = Builder::new(input.format, limits.max_chars);
        builder.set_bytes_read(decoded.bytes_read);
        builder.add_lossy_replacements(decoded.lossy_replacements);
        if input.format == DocumentFormat::Eml {
            if !emit_message(&mut builder, &decoded.text, cancel)? {
                return Err(ExtractError::Malformed {
                    format: DocumentFormat::Eml,
                    stage: ParseStage::Parse,
                });
            }
        } else {
            for record in split_records(&decoded.text) {
                if cancel.is_cancelled() {
                    return Err(ExtractError::Cancelled);
                }
                if !emit_message(&mut builder, record, cancel)? {
                    builder.add_failed_message();
                }
            }
            if u64::from(builder_failed(&builder)) > u64::from(limits.max_failed_records) {
                return Err(ExtractError::Malformed {
                    format: DocumentFormat::Mbox,
                    stage: ParseStage::Parse,
                });
            }
        }
        crate::registry::finish(builder, limits, cancel)
    }
}

fn builder_failed(builder: &Builder) -> u32 {
    builder.failed_messages()
}

/// Split an mbox into records at `From ` lines.
pub(crate) fn split_records(text: &str) -> Vec<&str> {
    let mut records: Vec<&str> = Vec::new();
    let mut start: Option<usize> = None;
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        if line.starts_with("From ") {
            if let Some(previous) = start {
                records.push(&text[previous..offset]);
            }
            start = Some(offset);
        }
        offset += line.len();
    }
    if let Some(previous) = start
        && previous < text.len()
    {
        records.push(&text[previous..]);
    }
    records
}

/// Parse and emit one message; `false` when it is malformed.
fn emit_message(
    builder: &mut Builder,
    raw: &str,
    cancel: &CancelToken,
) -> Result<bool, ExtractError> {
    let mut body = raw;
    if let Some(stripped) = raw.strip_prefix("From ") {
        body = match stripped.find('\n') {
            Some(end) => &stripped[end + 1..],
            None => "",
        };
    }
    let Some(message) = Message::parse(body) else {
        return Ok(false);
    };
    let header = message.header_block();
    if !header.is_empty() {
        builder.block(BlockKind::MessageHeader, None, None, &header)?;
    }
    if cancel.is_cancelled() {
        return Err(ExtractError::Cancelled);
    }
    match message.body {
        Body::Plain(text) => {
            for line in text.lines() {
                let line = line.trim();
                if !line.is_empty() {
                    builder.block(BlockKind::Paragraph, None, None, line)?;
                }
            }
        }
        Body::Html(html) => {
            let _ = build_html(builder, &html)?;
        }
        Body::Empty => {}
    }
    Ok(true)
}

enum Body {
    Plain(String),
    Html(String),
    Empty,
}

struct Message {
    subject: String,
    from: String,
    to: String,
    date: String,
    body: Body,
}

impl Message {
    fn parse(raw: &str) -> Option<Self> {
        let (headers, body) = split_headers(raw)?;
        let mut subject = String::new();
        let mut from = String::new();
        let mut to = String::new();
        let mut date = String::new();
        let mut content_type = String::new();
        let mut content_type_raw = String::new();
        let mut transfer = String::new();
        for (name, value) in &headers {
            match name.as_str() {
                "subject" => subject = value.clone(),
                "from" => from = value.clone(),
                "to" => to = value.clone(),
                "date" => date = value.clone(),
                "content-type" => {
                    content_type = value.to_ascii_lowercase();
                    content_type_raw = value.clone();
                }
                "content-transfer-encoding" => transfer = value.to_ascii_lowercase(),
                _ => {}
            }
        }
        let decoded = decode_transfer(body, transfer.trim());
        let body = if content_type.starts_with("multipart/") {
            let boundary = boundary_of(&content_type_raw).unwrap_or_default();
            let parts = split_parts(&decoded, &boundary);
            let mut chosen = Body::Empty;
            for part in parts {
                let Some((part_headers, part_body)) = split_headers(part) else {
                    continue;
                };
                let part_type = header_value(&part_headers, "content-type")
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let part_transfer = header_value(&part_headers, "content-transfer-encoding")
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let part_body = decode_transfer(part_body, part_transfer.trim());
                if part_type.starts_with("multipart/") {
                    if let Some(inner) = Message::parse(part)
                        && !matches!(inner.body, Body::Empty)
                    {
                        return Some(Self {
                            subject,
                            from,
                            to,
                            date,
                            body: inner.body,
                        });
                    }
                    continue;
                }
                if part_type.starts_with("text/plain") && matches!(chosen, Body::Empty) {
                    chosen = Body::Plain(charset_decode(&part_type, &part_body));
                } else if part_type.starts_with("text/html") && matches!(chosen, Body::Empty) {
                    chosen = Body::Html(charset_decode(&part_type, &part_body));
                }
            }
            chosen
        } else if content_type.starts_with("text/html") {
            Body::Html(charset_decode(&content_type, &decoded))
        } else {
            Body::Plain(charset_decode(&content_type, &decoded))
        };
        Some(Self {
            subject,
            from,
            to,
            date,
            body,
        })
    }

    fn header_block(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        for (label, value) in [
            ("Subject", &self.subject),
            ("From", &self.from),
            ("To", &self.to),
            ("Date", &self.date),
        ] {
            let value = value.trim();
            if !value.is_empty() {
                lines.push(format!("{label}: {value}"));
            }
        }
        lines.join("\n")
    }
}

fn split_headers(raw: &str) -> Option<(Vec<(String, String)>, &str)> {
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
            Some((name, value)) => {
                current = Some((name.trim().to_ascii_lowercase(), value.to_string()));
            }
            None => {
                // A line that is neither a header nor a continuation: the
                // record is malformed.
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

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(candidate, _)| candidate == name)
        .map(|(_, value)| value.as_str())
}

fn boundary_of(content_type: &str) -> Option<String> {
    let position = content_type.find("boundary=")?;
    let value = content_type[position + "boundary=".len()..].trim();
    let value = value.strip_prefix('"').unwrap_or(value);
    let end = value.find(['"', ';']).unwrap_or(value.len());
    Some(value[..end].to_string())
}

fn split_parts<'a>(body: &'a str, boundary: &str) -> Vec<&'a str> {
    if boundary.is_empty() {
        return Vec::new();
    }
    let marker = format!("--{boundary}");
    let mut parts: Vec<&str> = Vec::new();
    let mut start: Option<usize> = None;
    let mut offset = 0usize;
    for line in body.split_inclusive('\n') {
        if line.trim_end().starts_with(&marker) {
            if let Some(previous) = start {
                parts.push(&body[previous..offset]);
            }
            start = Some(offset + line.len());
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

fn decode_transfer(body: &str, encoding: &str) -> String {
    match encoding {
        "base64" => decode_base64(body),
        "quoted-printable" => decode_quoted_printable(body),
        _ => body.to_string(),
    }
}

fn charset_decode(content_type: &str, body: &str) -> String {
    if content_type.contains("charset=iso-8859-1")
        || content_type.contains("charset=latin1")
        || content_type.contains("charset=windows-1252")
    {
        // Latin-1 survives a lossy UTF-8 decode as replacement noise, so map
        // the bytes back explicitly when they are not already UTF-8.
        if std::str::from_utf8(body.as_bytes()).is_ok() && !body.contains('\u{FFFD}') {
            return body.to_string();
        }
        return body
            .chars()
            .map(|character| {
                let code = u32::from(character);
                if code <= 0xFF {
                    char::from_u32(code).unwrap_or(character)
                } else {
                    character
                }
            })
            .collect();
    }
    body.to_string()
}

/// Decode base64, ignoring whitespace and stopping at the padding.
pub(crate) fn decode_base64(input: &str) -> String {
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
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Decode quoted-printable, dropping soft line breaks.
pub(crate) fn decode_quoted_printable(input: &str) -> String {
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
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => 255,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::Builder;

    fn build_mbox(text: &str) -> crate::blocks::RawDocument {
        let mut builder = Builder::new(DocumentFormat::Mbox, 1_000_000);
        for record in split_records(text) {
            if !emit_message(&mut builder, record, &CancelToken::new()).expect("record") {
                builder.add_failed_message();
            }
        }
        builder.finish().expect("raw")
    }

    // SPEC-0008-R2: the four header fields form one MessageHeader block.
    #[test]
    fn message_headers_form_one_block() {
        let message = "From a@b Mon Jan 1 00:00:00 2024\n\
Subject: Renewal\nFrom: a@b\nTo: c@d\nDate: Mon, 1 Jan 2024\n\n\
Body line one.\nBody line two.\n";
        let raw = build_mbox(message);
        assert_eq!(raw.blocks[0].kind, BlockKind::MessageHeader);
        let header = raw.text.split('\n').take(4).collect::<Vec<_>>().join(" | ");
        assert!(header.contains("Subject: Renewal"), "header={header}");
        assert!(header.contains("From: a@b"), "header={header}");
        assert!(raw.text.contains("Body line one."), "text={:?}", raw.text);
    }

    // SPEC-0008-R4: a malformed record is counted and the file continues.
    #[test]
    fn malformed_mbox_record_is_counted_and_the_file_continues() {
        let text = "From a@b Mon Jan 1 00:00:00 2024\n\
Subject: One\n\nFirst body.\n\
From a@b Mon Jan 1 00:00:00 2024\n\
this line is not a header\n\
From a@b Mon Jan 1 00:00:00 2024\n\
Subject: Three\n\nThird body.\n";
        let raw = build_mbox(text);
        assert_eq!(raw.failed_messages, 1);
        assert!(raw.text.contains("First body."), "text={:?}", raw.text);
        assert!(raw.text.contains("Third body."), "text={:?}", raw.text);
    }

    // SPEC-0008-R2: multipart prefers text/plain and never opens attachments.
    #[test]
    fn multipart_prefers_the_plain_text_part() {
        let message = "From a@b Mon Jan 1 00:00:00 2024\n\
Subject: Parts\n\
Content-Type: multipart/mixed; boundary=\"X\"\n\n\
--X\nContent-Type: text/plain; charset=utf-8\n\nPlain wins.\n\
--X\nContent-Type: application/pdf\nContent-Transfer-Encoding: base64\n\nJVBERi0=\n\
--X--\n";
        let raw = build_mbox(message);
        assert!(raw.text.contains("Plain wins."), "text={:?}", raw.text);
        assert!(!raw.text.contains("JVBERi0"), "attachment leaked");
    }

    // SPEC-0008-R2: a text/html body is converted, never emitted as markup.
    #[test]
    fn html_body_is_converted() {
        let message = "From a@b Mon Jan 1 00:00:00 2024\n\
Subject: Html\nContent-Type: text/html; charset=utf-8\n\n\
<html><body><p>Hello <b>there</b></p></body></html>\n";
        let raw = build_mbox(message);
        assert!(raw.text.contains("Hello there"), "text={:?}", raw.text);
        assert!(!raw.text.contains('<'), "markup leaked");
    }

    #[test]
    fn base64_and_quoted_printable_decode() {
        assert_eq!(decode_base64("SGVsbG8="), "Hello");
        assert_eq!(decode_quoted_printable("caf=C3=A9"), "café");
        assert_eq!(decode_quoted_printable("soft=\nbreak"), "softbreak");
    }
}
