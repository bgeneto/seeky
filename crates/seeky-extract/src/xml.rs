//! A small, allocation-light XML scanner for the container formats.
//!
//! The office formats (DOCX, PPTX, ODT) and EPUB store their content as XML
//! with a known body order. A full XML library would be a new dependency with
//! its own licence pin (SPEC-0008 §7 Q5), so this scanner reads exactly what
//! those formats need: start and end tags, their attribute slice, text, CDATA,
//! and comments, with named and numeric character references decoded. It never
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

/// The names of characters of HTML 4.01, and `apos`, sorted for a binary search.
/// Names are case-sensitive. XML has only five of them, but HTML pages, EPUB
/// chapters, and mail bodies use the others.
pub(crate) const NAMED_CHARACTERS: &[(&str, char)] = &[
    ("AElig", '\u{C6}'),
    ("Aacute", '\u{C1}'),
    ("Acirc", '\u{C2}'),
    ("Agrave", '\u{C0}'),
    ("Alpha", '\u{391}'),
    ("Aring", '\u{C5}'),
    ("Atilde", '\u{C3}'),
    ("Auml", '\u{C4}'),
    ("Beta", '\u{392}'),
    ("Ccedil", '\u{C7}'),
    ("Chi", '\u{3A7}'),
    ("Dagger", '\u{2021}'),
    ("Delta", '\u{394}'),
    ("ETH", '\u{D0}'),
    ("Eacute", '\u{C9}'),
    ("Ecirc", '\u{CA}'),
    ("Egrave", '\u{C8}'),
    ("Epsilon", '\u{395}'),
    ("Eta", '\u{397}'),
    ("Euml", '\u{CB}'),
    ("Gamma", '\u{393}'),
    ("Iacute", '\u{CD}'),
    ("Icirc", '\u{CE}'),
    ("Igrave", '\u{CC}'),
    ("Iota", '\u{399}'),
    ("Iuml", '\u{CF}'),
    ("Kappa", '\u{39A}'),
    ("Lambda", '\u{39B}'),
    ("Mu", '\u{39C}'),
    ("Ntilde", '\u{D1}'),
    ("Nu", '\u{39D}'),
    ("OElig", '\u{152}'),
    ("Oacute", '\u{D3}'),
    ("Ocirc", '\u{D4}'),
    ("Ograve", '\u{D2}'),
    ("Omega", '\u{3A9}'),
    ("Omicron", '\u{39F}'),
    ("Oslash", '\u{D8}'),
    ("Otilde", '\u{D5}'),
    ("Ouml", '\u{D6}'),
    ("Phi", '\u{3A6}'),
    ("Pi", '\u{3A0}'),
    ("Prime", '\u{2033}'),
    ("Psi", '\u{3A8}'),
    ("Rho", '\u{3A1}'),
    ("Scaron", '\u{160}'),
    ("Sigma", '\u{3A3}'),
    ("THORN", '\u{DE}'),
    ("Tau", '\u{3A4}'),
    ("Theta", '\u{398}'),
    ("Uacute", '\u{DA}'),
    ("Ucirc", '\u{DB}'),
    ("Ugrave", '\u{D9}'),
    ("Upsilon", '\u{3A5}'),
    ("Uuml", '\u{DC}'),
    ("Xi", '\u{39E}'),
    ("Yacute", '\u{DD}'),
    ("Yuml", '\u{178}'),
    ("Zeta", '\u{396}'),
    ("aacute", '\u{E1}'),
    ("acirc", '\u{E2}'),
    ("acute", '\u{B4}'),
    ("aelig", '\u{E6}'),
    ("agrave", '\u{E0}'),
    ("alefsym", '\u{2135}'),
    ("alpha", '\u{3B1}'),
    ("amp", '\u{26}'),
    ("and", '\u{2227}'),
    ("ang", '\u{2220}'),
    ("apos", '\u{27}'),
    ("aring", '\u{E5}'),
    ("asymp", '\u{2248}'),
    ("atilde", '\u{E3}'),
    ("auml", '\u{E4}'),
    ("bdquo", '\u{201E}'),
    ("beta", '\u{3B2}'),
    ("brvbar", '\u{A6}'),
    ("bull", '\u{2022}'),
    ("cap", '\u{2229}'),
    ("ccedil", '\u{E7}'),
    ("cedil", '\u{B8}'),
    ("cent", '\u{A2}'),
    ("chi", '\u{3C7}'),
    ("circ", '\u{2C6}'),
    ("clubs", '\u{2663}'),
    ("cong", '\u{2245}'),
    ("copy", '\u{A9}'),
    ("crarr", '\u{21B5}'),
    ("cup", '\u{222A}'),
    ("curren", '\u{A4}'),
    ("dArr", '\u{21D3}'),
    ("dagger", '\u{2020}'),
    ("darr", '\u{2193}'),
    ("deg", '\u{B0}'),
    ("delta", '\u{3B4}'),
    ("diams", '\u{2666}'),
    ("divide", '\u{F7}'),
    ("eacute", '\u{E9}'),
    ("ecirc", '\u{EA}'),
    ("egrave", '\u{E8}'),
    ("empty", '\u{2205}'),
    ("emsp", '\u{2003}'),
    ("ensp", '\u{2002}'),
    ("epsilon", '\u{3B5}'),
    ("equiv", '\u{2261}'),
    ("eta", '\u{3B7}'),
    ("eth", '\u{F0}'),
    ("euml", '\u{EB}'),
    ("euro", '\u{20AC}'),
    ("exist", '\u{2203}'),
    ("fnof", '\u{192}'),
    ("forall", '\u{2200}'),
    ("frac12", '\u{BD}'),
    ("frac14", '\u{BC}'),
    ("frac34", '\u{BE}'),
    ("frasl", '\u{2044}'),
    ("gamma", '\u{3B3}'),
    ("ge", '\u{2265}'),
    ("gt", '\u{3E}'),
    ("hArr", '\u{21D4}'),
    ("harr", '\u{2194}'),
    ("hearts", '\u{2665}'),
    ("hellip", '\u{2026}'),
    ("iacute", '\u{ED}'),
    ("icirc", '\u{EE}'),
    ("iexcl", '\u{A1}'),
    ("igrave", '\u{EC}'),
    ("image", '\u{2111}'),
    ("infin", '\u{221E}'),
    ("int", '\u{222B}'),
    ("iota", '\u{3B9}'),
    ("iquest", '\u{BF}'),
    ("isin", '\u{2208}'),
    ("iuml", '\u{EF}'),
    ("kappa", '\u{3BA}'),
    ("lArr", '\u{21D0}'),
    ("lambda", '\u{3BB}'),
    ("lang", '\u{2329}'),
    ("laquo", '\u{AB}'),
    ("larr", '\u{2190}'),
    ("lceil", '\u{2308}'),
    ("ldquo", '\u{201C}'),
    ("le", '\u{2264}'),
    ("lfloor", '\u{230A}'),
    ("lowast", '\u{2217}'),
    ("loz", '\u{25CA}'),
    ("lrm", '\u{200E}'),
    ("lsaquo", '\u{2039}'),
    ("lsquo", '\u{2018}'),
    ("lt", '\u{3C}'),
    ("macr", '\u{AF}'),
    ("mdash", '\u{2014}'),
    ("micro", '\u{B5}'),
    ("middot", '\u{B7}'),
    ("minus", '\u{2212}'),
    ("mu", '\u{3BC}'),
    ("nabla", '\u{2207}'),
    ("nbsp", '\u{A0}'),
    ("ndash", '\u{2013}'),
    ("ne", '\u{2260}'),
    ("ni", '\u{220B}'),
    ("not", '\u{AC}'),
    ("notin", '\u{2209}'),
    ("nsub", '\u{2284}'),
    ("ntilde", '\u{F1}'),
    ("nu", '\u{3BD}'),
    ("oacute", '\u{F3}'),
    ("ocirc", '\u{F4}'),
    ("oelig", '\u{153}'),
    ("ograve", '\u{F2}'),
    ("oline", '\u{203E}'),
    ("omega", '\u{3C9}'),
    ("omicron", '\u{3BF}'),
    ("oplus", '\u{2295}'),
    ("or", '\u{2228}'),
    ("ordf", '\u{AA}'),
    ("ordm", '\u{BA}'),
    ("oslash", '\u{F8}'),
    ("otilde", '\u{F5}'),
    ("otimes", '\u{2297}'),
    ("ouml", '\u{F6}'),
    ("para", '\u{B6}'),
    ("part", '\u{2202}'),
    ("permil", '\u{2030}'),
    ("perp", '\u{22A5}'),
    ("phi", '\u{3C6}'),
    ("pi", '\u{3C0}'),
    ("piv", '\u{3D6}'),
    ("plusmn", '\u{B1}'),
    ("pound", '\u{A3}'),
    ("prime", '\u{2032}'),
    ("prod", '\u{220F}'),
    ("prop", '\u{221D}'),
    ("psi", '\u{3C8}'),
    ("quot", '\u{22}'),
    ("rArr", '\u{21D2}'),
    ("radic", '\u{221A}'),
    ("rang", '\u{232A}'),
    ("raquo", '\u{BB}'),
    ("rarr", '\u{2192}'),
    ("rceil", '\u{2309}'),
    ("rdquo", '\u{201D}'),
    ("real", '\u{211C}'),
    ("reg", '\u{AE}'),
    ("rfloor", '\u{230B}'),
    ("rho", '\u{3C1}'),
    ("rlm", '\u{200F}'),
    ("rsaquo", '\u{203A}'),
    ("rsquo", '\u{2019}'),
    ("sbquo", '\u{201A}'),
    ("scaron", '\u{161}'),
    ("sdot", '\u{22C5}'),
    ("sect", '\u{A7}'),
    ("shy", '\u{AD}'),
    ("sigma", '\u{3C3}'),
    ("sigmaf", '\u{3C2}'),
    ("sim", '\u{223C}'),
    ("spades", '\u{2660}'),
    ("sub", '\u{2282}'),
    ("sube", '\u{2286}'),
    ("sum", '\u{2211}'),
    ("sup", '\u{2283}'),
    ("sup1", '\u{B9}'),
    ("sup2", '\u{B2}'),
    ("sup3", '\u{B3}'),
    ("supe", '\u{2287}'),
    ("szlig", '\u{DF}'),
    ("tau", '\u{3C4}'),
    ("there4", '\u{2234}'),
    ("theta", '\u{3B8}'),
    ("thetasym", '\u{3D1}'),
    ("thinsp", '\u{2009}'),
    ("thorn", '\u{FE}'),
    ("tilde", '\u{2DC}'),
    ("times", '\u{D7}'),
    ("trade", '\u{2122}'),
    ("uArr", '\u{21D1}'),
    ("uacute", '\u{FA}'),
    ("uarr", '\u{2191}'),
    ("ucirc", '\u{FB}'),
    ("ugrave", '\u{F9}'),
    ("uml", '\u{A8}'),
    ("upsih", '\u{3D2}'),
    ("upsilon", '\u{3C5}'),
    ("uuml", '\u{FC}'),
    ("weierp", '\u{2118}'),
    ("xi", '\u{3BE}'),
    ("yacute", '\u{FD}'),
    ("yen", '\u{A5}'),
    ("yuml", '\u{FF}'),
    ("zeta", '\u{3B6}'),
    ("zwj", '\u{200D}'),
    ("zwnj", '\u{200C}'),
];

/// Furthest byte offset, from the `&`, at which an entity reference's `;` may
/// sit (`&thetasym;` and `&#1114111;` put it at byte 9).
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

/// Decode the named and numeric character references. A name that is not in
/// [`NAMED_CHARACTERS`], and a reference without its `;`, stay as written.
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
        let decoded = match entity.strip_prefix('#') {
            Some(numeric) => {
                let code = if let Some(hex) = numeric
                    .strip_prefix('x')
                    .or_else(|| numeric.strip_prefix('X'))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    numeric.parse::<u32>().ok()
                };
                code.and_then(char::from_u32)
            }
            None => NAMED_CHARACTERS
                .binary_search_by_key(&entity, |&(name, _)| name)
                .ok()
                .map(|at| NAMED_CHARACTERS[at].1),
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

    // SPEC-0008-R2: all names of HTML 4.01 and `apos`, each once and in order,
    // and each one short enough to be read.
    #[test]
    fn the_table_of_names_is_complete_and_sorted() {
        assert_eq!(NAMED_CHARACTERS.len(), 253);
        assert!(
            NAMED_CHARACTERS
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0)
        );
        for &(name, _) in NAMED_CHARACTERS {
            assert!(name.len() < MAX_ENTITY_SEMICOLON, "{name}");
        }

        // The Latin-1 characters and the Greek letters have no gap.
        let characters: std::collections::BTreeSet<char> =
            NAMED_CHARACTERS.iter().map(|&(_, read)| read).collect();
        assert_eq!(characters.len(), NAMED_CHARACTERS.len());
        for expected in ('\u{A0}'..='\u{FF}')
            .chain('\u{391}'..='\u{3A1}')
            .chain('\u{3A3}'..='\u{3A9}')
            .chain('\u{3B1}'..='\u{3C9}')
        {
            assert!(characters.contains(&expected), "{expected:?}");
        }

        for (written, read) in [
            ("&AElig;", "\u{C6}"),
            ("&aelig;", "\u{E6}"),
            ("&apos;", "'"),
            ("&hellip;", "\u{2026}"),
            ("&lang;", "\u{2329}"),
            ("&thetasym;", "\u{3D1}"),
            ("&zwnj;", "\u{200C}"),
        ] {
            assert_eq!(decode_entities(written), read, "{written}");
        }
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
