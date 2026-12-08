//! A small, allocation-light XML scanner for the container formats.
//!
//! The office formats (DOCX, PPTX, ODT) and EPUB store their content as XML
//! with a known body order. A full XML library would be a new dependency with
//! its own licence pin (SPEC-0008 §7 Q5), so this scanner reads exactly what
//! those formats need: start and end tags, their attribute slice, text, CDATA,
//! and comments, with the predefined and numeric entities decoded. It never
//! panics on malformed input; it simply stops.

use std::borrow::Cow;

/// One scanner event.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Event<'a> {
    /// A start tag with its raw attribute slice.
    Start {
        /// Qualified name as written, for example `w:p`.
        name: &'a str,
        /// The raw attribute text between the name and the closing `>`.
        attrs: &'a str,
        /// Whether the tag closed itself.
        self_closing: bool,
    },
    /// An end tag.
    End {
        /// Qualified name as written.
        name: &'a str,
    },
    /// Character data with entities decoded.
    Text(Cow<'a, str>),
}

/// The local part of a qualified XML name (`w:p` to `p`).
#[must_use]
pub(crate) fn local_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    }
}

/// Value of the first attribute whose local name matches.
///
/// Namespaces are ignored on purpose: each container format uses one namespace
/// per element family, and the caller only asks for the attribute it needs.
#[must_use]
pub(crate) fn attribute<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let bytes = attrs.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let name_start = index;
        while index < bytes.len() && !matches!(bytes[index], b'=' | b' ' | b'\t' | b'\r' | b'\n') {
            index += 1;
        }
        let candidate = &attrs[name_start..index];
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'=' {
            // Attribute without a value; skip to the next one.
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            return None;
        }
        let quote = bytes[index];
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        index += 1;
        let value_start = index;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        let value = &attrs[value_start..index.min(attrs.len())];
        index = index.saturating_add(1);
        if local_name(candidate) == name {
            return Some(value);
        }
    }
    None
}

/// Iterate the events of an XML document.
pub(crate) struct Events<'a> {
    input: &'a str,
    position: usize,
    preserve_whitespace: bool,
}

impl<'a> Events<'a> {
    /// Scan one document, dropping whitespace-only text runs.
    pub(crate) fn new(input: &'a str) -> Self {
        Self {
            input,
            position: 0,
            preserve_whitespace: false,
        }
    }

    /// Scan one document while keeping whitespace-only text runs intact
    /// (needed for `xml:space="preserve"` runs in Office/ODF XML).
    pub(crate) fn new_preserving_whitespace(input: &'a str) -> Self {
        Self {
            input,
            position: 0,
            preserve_whitespace: true,
        }
    }
}

impl<'a> Iterator for Events<'a> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.input.as_bytes();
        loop {
            if self.position >= bytes.len() {
                return None;
            }
            if bytes[self.position] != b'<' {
                let start = self.position;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'<' {
                    end += 1;
                }
                self.position = end;
                let text = &self.input[start..end];
                if !self.preserve_whitespace && text.trim().is_empty() {
                    // Whitespace-only text carries no content in these formats.
                    continue;
                }
                return Some(Event::Text(decode_entities(text)));
            }

            // Comments and CDATA hold characters the tag scan cannot skip.
            if self.input[self.position..].starts_with("<!--") {
                if let Some(close) = self.input[self.position + 4..].find("-->") {
                    self.position += 4 + close + 3;
                } else {
                    self.position = bytes.len();
                }
                continue;
            }
            if self.input[self.position..].starts_with("<![CDATA[") {
                let start = self.position + 9;
                if let Some(close) = self.input[start..].find("]]>") {
                    let end = start + close;
                    let text = &self.input[start..end];
                    self.position = end + 3;
                    return Some(Event::Text(Cow::Borrowed(text)));
                }
                self.position = bytes.len();
                return None;
            }

            // A markup construct: find its closing '>' outside quotes.
            let mut index = self.position + 1;
            let mut quote = 0u8;
            while index < bytes.len() {
                let byte = bytes[index];
                if quote == 0 {
                    match byte {
                        b'"' | b'\'' => quote = byte,
                        b'>' => break,
                        _ => {}
                    }
                } else if byte == quote {
                    quote = 0;
                }
                index += 1;
            }
            let inner_end = index.min(bytes.len());
            let inner = &self.input[self.position + 1..inner_end];
            self.position = (inner_end + 1).min(bytes.len());

            if inner.starts_with('!') || inner.starts_with('?') {
                // Doctype or processing instruction: no content.
                continue;
            }
            if let Some(name) = inner.strip_prefix('/') {
                let name = name.trim();
                let name = name.split_ascii_whitespace().next().unwrap_or(name);
                return Some(Event::End { name });
            }

            let self_closing = inner.trim_end().ends_with('/');
            let body = if self_closing {
                inner.trim_end().strip_suffix('/').unwrap_or(inner)
            } else {
                inner
            };
            let name_end = body
                .find(|character: char| character.is_whitespace())
                .unwrap_or(body.len());
            let name = &body[..name_end];
            let attrs = &body[name_end..];
            if name.is_empty() {
                continue;
            }
            return Some(Event::Start {
                name,
                attrs,
                self_closing,
            });
        }
    }
}

/// Furthest byte offset, from the `&`, at which an entity reference's `;` may
/// sit (`&#1114111;` puts it at byte 9).
const MAX_ENTITY_SEMICOLON: usize = 10;

/// Byte offset of the `;` closing the entity reference that starts `rest`.
///
/// Only the next [`MAX_ENTITY_SEMICOLON`] bytes are searched, so a run of bare
/// `&` characters decodes in linear time: an unbounded search made each `&`
/// scan the rest of the text, and a few kilobytes of zipped XML could keep a
/// core busy for hours.
fn entity_semicolon(rest: &str) -> Option<usize> {
    let window = &rest.as_bytes()[..rest.len().min(MAX_ENTITY_SEMICOLON + 1)];
    window.iter().position(|byte| *byte == b';')
}

/// Decode the predefined and numeric XML entities.
#[must_use]
pub(crate) fn decode_entities(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        rest = &rest[position..];
        let Some(semicolon) = entity_semicolon(rest) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..semicolon];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{00A0}'),
            _ => entity.strip_prefix('#').and_then(|numeric| {
                let code = if let Some(hex) = numeric
                    .strip_prefix('x')
                    .or_else(|| numeric.strip_prefix('X'))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    numeric.parse::<u32>().ok()
                };
                code.and_then(char::from_u32)
            }),
        };
        match decoded {
            Some(character) => {
                out.push(character);
                rest = &rest[semicolon + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0008-R2: the scanner reports start tags, attributes, text, and end
    // tags in document order.
    #[test]
    fn scanner_reports_structure_in_order() {
        let xml = r#"<w:body><w:p><w:pStyle w:val="Heading1"/><w:t xml:space="preserve">Hi &amp; bye</w:t></w:p></w:body>"#;
        let events: Vec<Event<'_>> = Events::new(xml).collect();
        assert!(matches!(events[0], Event::Start { name: "w:body", .. }));
        assert!(matches!(events[1], Event::Start { name: "w:p", .. }));
        let Event::Start { attrs, .. } = events[2] else {
            panic!("expected a start tag");
        };
        assert_eq!(attribute(attrs, "val"), Some("Heading1"));
        assert_eq!(events[4], Event::Text(Cow::Borrowed("Hi & bye")));
        assert_eq!(events[5], Event::End { name: "w:t" });
    }

    // Malformed input is skipped, never a panic.
    #[test]
    fn scanner_never_panics_on_malformed_input() {
        for sample in [
            "",
            "<",
            "<a",
            "<a href='unterminated>",
            "<!-- unterminated",
            "<![CDATA[unterminated",
            "<a></b></c>",
            "&&&;;&#zz;&#xZZ;",
        ] {
            let events: Vec<Event<'_>> = Events::new(sample).collect();
            let _ = events.len();
        }
    }

    #[test]
    fn local_names_ignore_the_prefix() {
        assert_eq!(local_name("w:val"), "val");
        assert_eq!(local_name("val"), "val");
        assert_eq!(local_name(""), "");
    }

    #[test]
    fn numeric_entities_decode() {
        assert_eq!(decode_entities("A&#233;B&#x41;C").as_ref(), "AéBAC");
    }

    // An entity's `;` is only looked for within reach of the longest entity, so
    // a distant `;` never turns a bare `&` into a reference, and the longest
    // numeric references still decode.
    #[test]
    fn entity_references_end_within_a_bounded_window() {
        assert_eq!(
            decode_entities("&#x10FFFF;&#1114111;").as_ref(),
            "\u{10FFFF}\u{10FFFF}"
        );
        assert_eq!(
            decode_entities("AT&T sells phones; ok").as_ref(),
            "AT&T sells phones; ok"
        );
        assert_eq!(decode_entities("é&é;&amp;").as_ref(), "é&é;&");
    }

    // Regression: each bare `&` used to search the whole remaining text for a
    // `;`, so decoding was quadratic: four million bare ampersands (a few
    // kilobytes once zipped) took minutes. Linear decoding takes milliseconds,
    // so the generous bound below fails only on the quadratic behaviour.
    #[test]
    fn bare_ampersand_runs_decode_in_linear_time() {
        let input = "&".repeat(4_000_000);
        let started = std::time::Instant::now();
        let decoded = decode_entities(&input);
        let elapsed = started.elapsed();
        assert_eq!(decoded.len(), input.len());
        assert!(
            elapsed < std::time::Duration::from_secs(10),
            "decoding took {elapsed:?}"
        );
    }
}
