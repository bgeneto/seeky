//! Zero-dependency streaming HTML sanitizer and folded text-node highlight
//! injector for locked-down iframe preview (SPEC-0002-R67, ADR-0088).
//!
//! Defense-in-depth Layer 1 + Layer 2:
//! - Strips active/dangerous tags (`<script>`, `<iframe>`, `<frame>`,
//!   `<frameset>`, `<object>`, `<embed>`, `<applet>`, `<noscript>`, `<base>`,
//!   `<link>`, and `<meta http-equiv="refresh|content-security-policy|set-cookie">`).
//! - Strips all `on*` event handler attributes, `formaction`/`action`/`srcdoc`,
//!   `javascript:`/`vbscript:`/`data:text/html`/`data:image/svg+xml` URLs, and
//!   all remote `http://`/`https://`/`//` URLs (including CSS `@import` and
//!   `url(...)`).
//! - Preserves local `<style>` rules and inline `style` attributes after CSS
//!   sanitization.
//! - Injects strict inner `<meta http-equiv="Content-Security-Policy" ...>`
//!   and wraps matched folded terms in text nodes with
//!   `<mark class="seeky-hit">` (`id="seeky-first-hit"` on the first match).

use crate::preview::markdown::read_bounded_source;
use seeky_core::{PreviewHtml, find_folded_term_char_ranges};
use std::path::Path;

/// Strict inner document CSP injected into every sanitized HTML preview.
pub const PREVIEW_HTML_META_CSP: &str =
    "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;";

const HIGHLIGHT_STYLE_TAG: &str = "<style data-seeky-highlight>mark.seeky-hit{background-color:#facc15;color:#111827;border-radius:2px;padding:0 1px;}</style>";

/// Cap total `<mark>` injections per HTML preview to keep huge files fast.
const MAX_HTML_HIGHLIGHTS: usize = 512;

/// Read, sanitize, and highlight one HTML file for preview (SPEC-0002-R67).
#[must_use]
pub fn read_html_preview(
    path: &Path,
    terms: &[String],
    max_bytes: Option<usize>,
) -> Option<PreviewHtml> {
    let (raw_html, truncated, bytes_read) = read_bounded_source(path, max_bytes)?;
    let (html, match_count, has_first_hit) = sanitize_and_highlight_html(&raw_html, terms);
    Some(PreviewHtml {
        html,
        truncated,
        bytes_read,
        match_count,
        has_first_hit,
    })
}

/// Sanitize raw HTML and wrap folded query term matches in text nodes.
#[must_use]
pub fn sanitize_and_highlight_html(raw_html: &str, terms: &[String]) -> (String, u32, bool) {
    let mut out = String::with_capacity(raw_html.len() + 256);
    let mut match_count: u32 = 0;
    let mut has_first_hit = false;

    let mut head_injected = false;
    let mut in_head = false;
    let mut in_title = false;
    let mut in_style = false;
    let mut dropped_tag: Option<String> = None;

    let bytes = raw_html.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        // Find next '<'
        let next_lt = raw_html[i..].find('<').map(|rel| i + rel).unwrap_or(len);
        if next_lt > i {
            let text_chunk = &raw_html[i..next_lt];
            if dropped_tag.is_some() {
                // Discard content inside script/iframe/object/etc.
            } else if in_style {
                out.push_str(&sanitize_css(text_chunk));
            } else if in_title || in_head {
                out.push_str(&escape_html_text(&decode_html_entities(text_chunk)));
            } else {
                let decoded = decode_html_entities(text_chunk);
                emit_highlighted_text(
                    &decoded,
                    terms,
                    &mut out,
                    &mut match_count,
                    &mut has_first_hit,
                );
            }
            i = next_lt;
            if i >= len {
                break;
            }
        }

        // Now raw_html[i..] starts with '<'.
        // HTML comment: <!-- ... -->
        if raw_html[i..].starts_with("<!--") {
            if let Some(end_rel) = raw_html[i + 4..].find("-->") {
                i = i + 4 + end_rel + 3;
            } else {
                // Unclosed comment: stop cleanly without panicking.
                break;
            }
            continue;
        }

        // CDATA: <![CDATA[ ... ]]>
        if raw_html[i..].starts_with("<![CDATA[") {
            if let Some(end_rel) = raw_html[i + 9..].find("]]>") {
                i = i + 9 + end_rel + 3;
            } else {
                break;
            }
            continue;
        }

        // Doctype / declaration / processing instruction: <! ... > or <? ... >
        if raw_html[i..].starts_with("<!") || raw_html[i..].starts_with("<?") {
            if let Some(end_rel) = raw_html[i + 2..].find('>') {
                let decl = &raw_html[i..i + 2 + end_rel + 1];
                if dropped_tag.is_none()
                    && decl.len() >= 9
                    && decl[..9].eq_ignore_ascii_case("<!doctype")
                {
                    out.push_str("<!DOCTYPE html>");
                }
                i = i + 2 + end_rel + 1;
            } else {
                break;
            }
            continue;
        }

        // If we are inside a dropped raw-text tag (like <script> or <iframe>),
        // only exit when we see the matching closing tag </tag...>.
        if let Some(ref drop_name) = dropped_tag {
            if let Some((is_close, tag_name, tag_end)) = parse_tag_bounds(raw_html, i) {
                if is_close && tag_name == *drop_name {
                    dropped_tag = None;
                }
                i = tag_end;
            } else {
                // Stray '<' inside dropped tag: advance by one char.
                i += 1;
            }
            continue;
        }

        // If we are inside <style>, only exit on </style>.
        if in_style {
            if let Some((is_close, tag_name, tag_end)) = parse_tag_bounds(raw_html, i)
                && is_close
                && tag_name == "style"
            {
                in_style = false;
                out.push_str("</style>");
                i = tag_end;
                continue;
            }
            // Literal '<' inside CSS: consume up to next '<' or end.
            let next = raw_html[i + 1..]
                .find('<')
                .map(|rel| i + 1 + rel)
                .unwrap_or(len);
            out.push_str(&sanitize_css(&raw_html[i..next]));
            i = next;
            continue;
        }

        // Parse a normal opening or closing tag.
        let Some(parsed) = parse_tag(raw_html, i) else {
            // Stray '<' that does not form a valid tag: emit escaped '&lt;'.
            out.push_str("&lt;");
            i += 1;
            continue;
        };
        i = parsed.end_index;

        let tag = parsed.name.as_str();

        if parsed.is_closing {
            if is_dropped_content_tag(tag) || is_dropped_void_tag(tag) {
                continue;
            }
            if tag == "head" {
                in_head = false;
            } else if tag == "title" {
                in_title = false;
            }
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
            continue;
        }

        // Opening tag
        if is_dropped_content_tag(tag) {
            if !parsed.self_closing {
                dropped_tag = Some(parsed.name);
            }
            continue;
        }

        if is_dropped_void_tag(tag) {
            continue;
        }

        if tag == "meta" && is_dangerous_meta(&parsed.attrs) {
            continue;
        }

        if tag == "head" {
            in_head = true;
            out.push_str("<head>");
            if !head_injected {
                inject_security_head(&mut out);
                head_injected = true;
            }
            continue;
        }

        if tag == "body" && !head_injected {
            out.push_str("<head>");
            inject_security_head(&mut out);
            out.push_str("</head>");
            head_injected = true;
        }

        if tag == "title" && !parsed.self_closing {
            in_title = true;
        }
        if tag == "style" && !parsed.self_closing {
            in_style = true;
        }

        out.push('<');
        out.push_str(tag);
        for (attr_name, attr_val) in &parsed.attrs {
            if let Some(clean_val) = sanitize_attribute(tag, attr_name, attr_val.as_deref()) {
                out.push(' ');
                out.push_str(attr_name);
                if let Some(value) = clean_val {
                    out.push_str("=\"");
                    out.push_str(&escape_attr_value(&value));
                    out.push('"');
                }
            }
        }
        if parsed.self_closing {
            out.push_str(" />");
        } else {
            out.push('>');
        }
    }

    if !head_injected {
        let mut wrapped = String::with_capacity(out.len() + 256);
        wrapped.push_str("<!DOCTYPE html><html><head>");
        inject_security_head(&mut wrapped);
        wrapped.push_str("</head><body>");
        wrapped.push_str(&out);
        wrapped.push_str("</body></html>");
        return (wrapped, match_count, has_first_hit);
    }

    (out, match_count, has_first_hit)
}

fn inject_security_head(out: &mut String) {
    out.push_str("<meta charset=\"utf-8\">");
    out.push_str("<meta http-equiv=\"Content-Security-Policy\" content=\"");
    out.push_str(PREVIEW_HTML_META_CSP);
    out.push_str("\">");
    out.push_str(HIGHLIGHT_STYLE_TAG);
}

fn is_dropped_content_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script" | "iframe" | "frameset" | "object" | "applet" | "noscript"
    )
}

fn is_dropped_void_tag(tag: &str) -> bool {
    matches!(tag, "base" | "link" | "embed" | "frame")
}

fn is_dangerous_meta(attrs: &[(String, Option<String>)]) -> bool {
    for (name, val) in attrs {
        if name == "http-equiv"
            && let Some(v) = val
        {
            let lower = v.trim().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "refresh" | "content-security-policy" | "set-cookie" | "x-frame-options"
            ) {
                return true;
            }
        }
    }
    false
}

/// Sanitize one attribute. Returns:
/// - `None` to drop the attribute completely
/// - `Some(None)` for a boolean attribute
/// - `Some(Some(clean_value))` for a valued attribute
fn sanitize_attribute(tag: &str, attr_name: &str, value: Option<&str>) -> Option<Option<String>> {
    // Strip all inline event handlers (onclick, onerror, onload, ...).
    if attr_name.starts_with("on") {
        return None;
    }
    // Strip dangerous attributes unconditionally.
    if matches!(
        attr_name,
        "srcdoc"
            | "formaction"
            | "ping"
            | "dynsrc"
            | "lowsrc"
            | "background"
            | "srcset"
            | "integrity"
            | "crossorigin"
    ) {
        return None;
    }
    if attr_name == "action" && tag == "form" {
        return None;
    }

    let raw_val = match value {
        None => return Some(None),
        Some(v) => decode_html_entities(v),
    };

    if attr_name == "style" {
        let cleaned = sanitize_css(&raw_val);
        if cleaned.trim().is_empty() {
            return None;
        }
        return Some(Some(cleaned));
    }

    if matches!(
        attr_name,
        "href" | "src" | "poster" | "data" | "cite" | "xlink:href"
    ) {
        return sanitize_url_attribute(tag, attr_name, &raw_val).map(Some);
    }

    Some(Some(raw_val))
}

fn sanitize_url_attribute(tag: &str, attr_name: &str, raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Strip ASCII control characters and whitespace when checking the scheme
    // (defeats `java\tscript:` or `\x00javascript:`).
    let scheme_check: String = trimmed
        .chars()
        .filter(|ch| !ch.is_ascii_control() && !ch.is_whitespace())
        .map(|ch| ch.to_ascii_lowercase())
        .collect();

    if scheme_check.starts_with("javascript:")
        || scheme_check.starts_with("vbscript:")
        || scheme_check.starts_with("http:")
        || scheme_check.starts_with("https:")
        || scheme_check.starts_with("//")
        || scheme_check.starts_with("file:")
        || scheme_check.starts_with("ftp:")
        || scheme_check.starts_with("blob:")
    {
        return None;
    }

    if scheme_check.starts_with("data:") {
        // Only allow raster image data URIs in image/poster attributes.
        let is_safe_raster = scheme_check.starts_with("data:image/png")
            || scheme_check.starts_with("data:image/jpeg")
            || scheme_check.starts_with("data:image/jpg")
            || scheme_check.starts_with("data:image/gif")
            || scheme_check.starts_with("data:image/webp")
            || scheme_check.starts_with("data:image/bmp")
            || scheme_check.starts_with("data:image/avif");
        if is_safe_raster
            && matches!(attr_name, "src" | "poster")
            && matches!(tag, "img" | "source" | "video")
        {
            return Some(trimmed.to_string());
        }
        return None;
    }

    // Allow in-page fragment anchors (#section) on links.
    if trimmed.starts_with('#') && attr_name == "href" && matches!(tag, "a" | "area") {
        return Some(trimmed.to_string());
    }

    // Any other relative URL could attempt a local/origin fetch; drop it.
    None
}

/// Sanitize CSS text inside `<style>` or `style="..."` by removing `@import`,
/// legacy `expression(...)`, and any `url(...)` that is not a safe `data:` URI.
fn sanitize_css(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let lower = css.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let len = css.len();
    let mut i = 0usize;

    while i < len {
        // Strip @import ... ; (or until newline/EOF)
        if lower[i..].starts_with("@import") {
            if let Some(semi) = css[i..].find(';') {
                i = i + semi + 1;
            } else if let Some(nl) = css[i..].find('\n') {
                i = i + nl + 1;
            } else {
                break;
            }
            continue;
        }

        // Strip expression(...)
        if lower[i..].starts_with("expression(") {
            i = skip_balanced_parens(css, i + "expression".len());
            out.push_str("none");
            continue;
        }

        // Filter url(...)
        if lower[i..].starts_with("url(") {
            let end = skip_balanced_parens(css, i + 3);
            let inner = css[i + 4..end.saturating_sub(1)]
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .trim();
            let inner_lower = inner.to_ascii_lowercase();
            let safe_data = inner_lower.starts_with("data:image/png")
                || inner_lower.starts_with("data:image/jpeg")
                || inner_lower.starts_with("data:image/jpg")
                || inner_lower.starts_with("data:image/gif")
                || inner_lower.starts_with("data:image/webp")
                || inner_lower.starts_with("data:font/")
                || inner_lower.starts_with("data:application/font-woff");
            if safe_data {
                out.push_str(&css[i..end]);
            } else {
                out.push_str("none");
            }
            i = end;
            continue;
        }

        // Advance one UTF-8 character.
        let ch = css[i..].chars().next().unwrap_or(' ');
        // Ensure we advance even on multibyte chars cleanly.
        let _ = bytes;
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn skip_balanced_parens(text: &str, open_paren_index: usize) -> usize {
    let mut depth = 0usize;
    let mut i = open_paren_index;
    while i < text.len() {
        let ch = text[i..].chars().next().unwrap_or(' ');
        i += ch.len_utf8();
        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i;
            }
        }
    }
    text.len()
}

fn emit_highlighted_text(
    text: &str,
    terms: &[String],
    out: &mut String,
    match_count: &mut u32,
    has_first_hit: &mut bool,
) {
    if text.is_empty() {
        return;
    }
    let remaining = MAX_HTML_HIGHLIGHTS.saturating_sub(*match_count as usize);
    if terms.is_empty() || remaining == 0 {
        out.push_str(&escape_html_text(text));
        return;
    }

    let chars: Vec<char> = text.chars().collect();
    let ranges = find_folded_term_char_ranges(&chars, terms, remaining);
    if ranges.is_empty() {
        out.push_str(&escape_html_text(text));
        return;
    }

    // Merge overlapping ranges so nested <mark> tags are never emitted.
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
            continue;
        }
        merged.push((start, end));
    }

    let mut cursor = 0usize;
    for (start, end) in merged {
        if start > cursor {
            let prefix: String = chars[cursor..start].iter().collect();
            out.push_str(&escape_html_text(&prefix));
        }
        let matched: String = chars[start..end].iter().collect();
        if !*has_first_hit {
            out.push_str("<mark class=\"seeky-hit\" id=\"seeky-first-hit\">");
            *has_first_hit = true;
        } else {
            out.push_str("<mark class=\"seeky-hit\">");
        }
        out.push_str(&escape_html_text(&matched));
        out.push_str("</mark>");
        *match_count = match_count.saturating_add(1);
        cursor = end;
    }
    if cursor < chars.len() {
        let suffix: String = chars[cursor..].iter().collect();
        out.push_str(&escape_html_text(&suffix));
    }
}

struct ParsedTag {
    name: String,
    is_closing: bool,
    self_closing: bool,
    attrs: Vec<(String, Option<String>)>,
    end_index: usize,
}

fn parse_tag_bounds(input: &str, start: usize) -> Option<(bool, String, usize)> {
    let parsed = parse_tag(input, start)?;
    Some((parsed.is_closing, parsed.name, parsed.end_index))
}

fn parse_tag(input: &str, start: usize) -> Option<ParsedTag> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    if start >= len || bytes[start] != b'<' {
        return None;
    }
    let mut i = start + 1;
    let is_closing = if i < len && bytes[i] == b'/' {
        i += 1;
        true
    } else {
        false
    };

    let name_start = i;
    while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b':') {
        i += 1;
    }
    if i == name_start || !bytes[name_start].is_ascii_alphabetic() {
        return None;
    }
    let name = input[name_start..i].to_ascii_lowercase();

    let mut attrs: Vec<(String, Option<String>)> = Vec::new();
    let mut self_closing = false;

    while i < len {
        // Skip whitespace
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            // Unclosed tag at EOF: consume cleanly.
            return Some(ParsedTag {
                name,
                is_closing,
                self_closing,
                attrs,
                end_index: len,
            });
        }
        if bytes[i] == b'>' {
            return Some(ParsedTag {
                name,
                is_closing,
                self_closing,
                attrs,
                end_index: i + 1,
            });
        }
        if bytes[i] == b'/' {
            self_closing = true;
            i += 1;
            continue;
        }

        // Parse attribute name
        let attr_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'>' | b'/')
        {
            i += 1;
        }
        if i == attr_start {
            i += 1;
            continue;
        }
        let attr_name = input[attr_start..i].to_ascii_lowercase();

        // Skip whitespace before '='
        let mut j = i;
        while j < len && bytes[j].is_ascii_whitespace() {
            j += 1;
        }

        if j < len && bytes[j] == b'=' {
            i = j + 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= len {
                attrs.push((attr_name, Some(String::new())));
                break;
            }
            let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
                let quote = bytes[i];
                i += 1;
                let val_start = i;
                while i < len && bytes[i] != quote {
                    i += 1;
                }
                let slice = &input[val_start..i];
                if i < len && bytes[i] == quote {
                    i += 1;
                }
                slice.to_string()
            } else {
                let val_start = i;
                while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                input[val_start..i].to_string()
            };
            attrs.push((attr_name, Some(val)));
        } else {
            attrs.push((attr_name, None));
        }
    }

    Some(ParsedTag {
        name,
        is_closing,
        self_closing,
        attrs,
        end_index: len,
    })
}

fn escape_html_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_attr_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        let ch = input[i..].chars().next().unwrap_or(' ');
        if ch == '&'
            && let Some(semi_rel) = input[i + 1..].find(';')
            && semi_rel > 0
            && semi_rel <= 12
        {
            let entity = &input[i + 1..i + 1 + semi_rel];
            if let Some(decoded) = decode_entity(entity) {
                out.push(decoded);
                i += semi_rel + 2;
                continue;
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    if let Some(rest) = entity.strip_prefix('#') {
        let code = if let Some(hex) = rest.strip_prefix('x').or_else(|| rest.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            rest.parse::<u32>().ok()?
        };
        return char::from_u32(code);
    }
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00A0}'),
        "aacute" => Some('á'),
        "agrave" => Some('à'),
        "acirc" => Some('â'),
        "atilde" => Some('ã'),
        "ccedil" => Some('ç'),
        "eacute" => Some('é'),
        "ecirc" => Some('ê'),
        "iacute" => Some('í'),
        "oacute" => Some('ó'),
        "ocirc" => Some('ô'),
        "otilde" => Some('õ'),
        "uacute" => Some('ú'),
        "Aacute" => Some('Á'),
        "Ccedil" => Some('Ç'),
        "Eacute" => Some('É'),
        "Oacute" => Some('Ó'),
        "Uacute" => Some('Ú'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0002-R67
    #[test]
    fn html_sanitizer_strips_scripts_handlers_iframes_and_remote_urls() {
        let malicious = r##"
            <!doctype html>
            <html>
            <head>
              <base href="https://evil.example/">
              <meta http-equiv="refresh" content="0;url=https://evil.example/pwn">
              <link rel="stylesheet" href="https://cdn.example/evil.css">
              <script>alert('xss')</script>
              <style>
                @import url("https://evil.example/steal.css");
                body { color: #222; background-image: url(https://evil.example/bg.png); }
              </style>
            </head>
            <body onload="evil()">
              <h1 onclick="steal()">Safe Heading</h1>
              <iframe src="https://evil.example/frame">fallback</iframe>
              <object data="https://evil.example/obj.swf"></object>
              <embed src="https://evil.example/emb.swf">
              <a href="javascript:alert(1)">Click</a>
              <a href="https://external.example/track">External</a>
              <a href="#section-2">Anchor</a>
              <img src="https://evil.example/pixel.png" onerror="pwn()" alt="remote">
              <img src="data:image/png;base64,iVBORw0KGgo=" alt="inline">
              <img src="data:image/svg+xml,<svg onload=alert(1)>" alt="svg">
              <form action="https://evil.example/exfil"><button formaction="https://evil.example/b">Go</button></form>
              <p style="color: green; background: url('https://evil.example/p.gif'); width: expression(alert(1));">Body text</p>
            </body>
            </html>
        "##;

        let (clean, _, _) = sanitize_and_highlight_html(malicious, &[]);
        let lower = clean.to_ascii_lowercase();

        for forbidden in [
            "<script",
            "alert('xss')",
            "<iframe",
            "<object",
            "<embed",
            "<base",
            "<link",
            "http-equiv=\"refresh\"",
            "onload=",
            "onclick=",
            "onerror=",
            "javascript:",
            "https://evil.example",
            "https://cdn.example",
            "https://external.example",
            "@import",
            "expression(",
            "formaction=",
            "action=",
            "data:image/svg+xml",
        ] {
            assert!(
                !lower.contains(forbidden),
                "sanitized HTML must not contain {forbidden:?}; got:\n{clean}"
            );
        }

        // Safe content, inline data PNG, and fragment anchors remain intact.
        assert!(clean.contains("Safe Heading"));
        assert!(clean.contains("Body text"));
        assert!(clean.contains("href=\"#section-2\""));
        assert!(clean.contains("data:image/png;base64,iVBORw0KGgo="));
    }

    // SPEC-0002-R67
    #[test]
    fn html_sanitizer_preserves_local_styles_and_injects_strict_csp() {
        let html = r#"
            <html>
            <head>
              <meta http-equiv="Content-Security-Policy" content="default-src * 'unsafe-inline' 'unsafe-eval'">
              <style>.report-title { font-size: 20px; color: #1f2937; }</style>
            </head>
            <body>
              <h1 class="report-title" style="margin-bottom: 12px;">Quarterly Report</h1>
            </body>
            </html>
        "#;

        let (clean, _, _) = sanitize_and_highlight_html(html, &[]);
        assert!(clean.contains(PREVIEW_HTML_META_CSP));
        assert!(!clean.contains("'unsafe-eval'"));
        assert!(clean.contains(".report-title { font-size: 20px; color: #1f2937; }"));
        assert!(clean.contains("style=\"margin-bottom: 12px;\""));
        assert!(clean.contains("mark.seeky-hit"));
    }

    // SPEC-0002-R67
    #[test]
    fn html_highlighter_marks_folded_terms_only_in_text_nodes_and_sets_first_hit_id() {
        let html = r#"
            <html>
            <head>
              <title>Orcamento</title>
              <style>.orcamento { color: red; }</style>
            </head>
            <body>
              <div class="orcamento" data-label="Orçamento">
                <p>O Orçamento anual de 2026 e o or&ccedil;amento revisado.</p>
                <p>Outro orcamento final.</p>
              </div>
            </body>
            </html>
        "#;

        let terms = vec!["orcamento".to_string()];
        let (clean, count, has_first) = sanitize_and_highlight_html(html, &terms);

        assert_eq!(count, 3);
        assert!(has_first);
        // First hit gets id="seeky-first-hit", subsequent hits do not.
        assert_eq!(clean.matches("id=\"seeky-first-hit\"").count(), 1);
        assert_eq!(clean.matches("<mark class=\"seeky-hit\"").count(), 3);
        assert!(
            clean.contains("<mark class=\"seeky-hit\" id=\"seeky-first-hit\">Orçamento</mark>")
        );
        assert!(clean.contains("<mark class=\"seeky-hit\">orçamento</mark>"));
        assert!(clean.contains("<mark class=\"seeky-hit\">orcamento</mark>"));
        // Attributes, style rules, and title are NOT mutated with <mark>.
        assert!(clean.contains("class=\"orcamento\""));
        assert!(clean.contains("data-label=\"Orçamento\""));
        assert!(clean.contains(".orcamento { color: red; }"));
        assert!(clean.contains("<title>Orcamento</title>"));
    }

    // SPEC-0002-R67
    #[test]
    fn html_sanitizer_never_panics_on_malformed_or_truncated_markup() {
        let cases = [
            "",
            "<",
            "</",
            "<!-- unclosed comment",
            "<![CDATA[ unclosed cdata",
            "<script>unclosed script without closing tag",
            "<div class=\"unterminated attr>hello",
            "<p>a < b && c > d</p><style>body { background: url(unclosed",
            "<!doctype",
            "<img src=\"\" onerror=\"unclosed",
            "<<<<<>>>>>\"\"\"'''",
        ];

        for sample in cases {
            let (clean, _, _) = sanitize_and_highlight_html(sample, &["hello".to_string()]);
            assert!(clean.contains(PREVIEW_HTML_META_CSP));
        }
    }
}
