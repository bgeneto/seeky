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
//! - Puts one empty `<span id="seeky-passage">` where the passage begins in
//!   the visible text, and drops that name from the document itself.

use crate::preview::markdown::read_bounded_source;
use seeky_core::{Mark, Marker, PreviewHtml, find_passage};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Strict inner document CSP injected into every sanitized HTML preview.
pub const PREVIEW_HTML_META_CSP: &str =
    "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;";

/// Low-specificity system typographic fallback injected before author styles so
/// documents whose web fonts were blocked remain clean without overriding author
/// rules (SPEC-0002-R67).
const BASE_TYPOGRAPHY_STYLE_TAG: &str = "<style data-seeky-base>:where(html,body){font-family:system-ui,-apple-system,\"Segoe UI\",Roboto,sans-serif;line-height:1.5;}</style>";

const HIGHLIGHT_STYLE_TAG: &str = "<style data-seeky-highlight>mark.seeky-hit{background-color:#facc15;color:#111827;border-radius:2px;padding:0 1px;}</style>";

/// The name of the anchor where the passage begins (SPEC-0002-R81). Only the
/// sanitizer may use it.
const PASSAGE_ID: &str = "seeky-passage";

/// Cap total `<mark>` injections per HTML preview to keep huge files fast.
const MAX_HTML_HIGHLIGHTS: usize = 512;

/// Maximum bytes read for a single inlined local CSS stylesheet (128 KiB).
const MAX_INLINED_CSS_FILE_BYTES: usize = 128 * 1024;

/// Maximum cumulative bytes read across all inlined local CSS stylesheets (256 KiB).
const MAX_INLINED_CSS_TOTAL_BYTES: usize = 256 * 1024;

/// Maximum raw bytes read for a single inlined local raster image (512 KiB).
const MAX_INLINED_IMAGE_FILE_BYTES: usize = 512 * 1024;

/// Maximum cumulative raw bytes read across all inlined local raster images (1 MiB).
const MAX_INLINED_IMAGE_TOTAL_BYTES: usize = 1024 * 1024;

/// Output of `sanitize_and_highlight_html_with_base`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedHtml {
    pub html: String,
    pub match_count: u32,
    pub has_first_hit: bool,
    pub has_passage: bool,
    pub external_resources_blocked: bool,
}

/// Read, sanitize, and highlight one HTML file for preview (SPEC-0002-R67),
/// with an anchor where `passage` begins (R81).
#[must_use]
pub fn read_html_preview(
    path: &Path,
    marks: &[Mark],
    passage: Option<&str>,
    max_bytes: Option<usize>,
) -> Option<PreviewHtml> {
    let (raw_html, truncated, bytes_read) = read_bounded_source(path, max_bytes)?;
    let sanitized = sanitize_and_highlight_html_with_base(&raw_html, marks, passage, path.parent());
    Some(PreviewHtml {
        html: sanitized.html,
        truncated,
        bytes_read,
        match_count: sanitized.match_count,
        has_first_hit: sanitized.has_first_hit,
        has_passage: sanitized.has_passage,
        external_resources_blocked: sanitized.external_resources_blocked,
    })
}

/// Sanitize raw HTML and wrap the matches of `marks` in text nodes.
#[must_use]
pub fn sanitize_and_highlight_html(raw_html: &str, marks: &[Mark]) -> (String, u32, bool) {
    let result = sanitize_and_highlight_html_with_base(raw_html, marks, None, None);
    (result.html, result.match_count, result.has_first_hit)
}

/// Sanitize raw HTML, optionally inlining bounded local sibling CSS stylesheets
/// and raster images strictly contained within `base_dir`, and wrap the matches
/// of `marks` in text nodes (SPEC-0002-R67).
#[must_use]
pub fn sanitize_and_highlight_html_with_base(
    raw_html: &str,
    marks: &[Mark],
    passage: Option<&str>,
    base_dir: Option<&Path>,
) -> SanitizedHtml {
    let marker = Marker::new(marks);
    let mut inliner = LocalAssetInliner::new(base_dir);
    let mut out = String::with_capacity(raw_html.len() + 384);
    let mut match_count: u32 = 0;
    let mut has_first_hit = false;
    let mut external_resources_blocked = false;

    let mut head_injected = false;
    let mut in_head = false;
    let mut in_title = false;
    let mut in_style = false;
    let mut dropped_tag: Option<String> = None;
    let mut visible = passage.map(|_| VisibleText::default());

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
                let (cleaned, blocked) =
                    sanitize_css_with_inliner(text_chunk, base_dir, &mut inliner);
                external_resources_blocked |= blocked;
                out.push_str(&cleaned);
            } else if in_title || in_head {
                out.push_str(&escape_html_text(&decode_html_entities(text_chunk)));
            } else {
                let decoded = decode_html_entities(text_chunk);
                if let Some(visible) = visible.as_mut() {
                    visible.push(&decoded, out.len());
                }
                emit_highlighted_text(
                    &decoded,
                    &marker,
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
            let (cleaned, blocked) =
                sanitize_css_with_inliner(&raw_html[i..next], base_dir, &mut inliner);
            external_resources_blocked |= blocked;
            out.push_str(&cleaned);
            i = next;
            continue;
        }

        // Parse a normal opening or closing tag.
        let Some(parsed) = parse_tag(raw_html, i) else {
            // Stray '<' that does not form a valid tag: emit escaped '&lt;'.
            if !in_title
                && !in_head
                && let Some(visible) = visible.as_mut()
            {
                visible.push("<", out.len());
            }
            out.push_str("&lt;");
            i += 1;
            continue;
        };
        i = parsed.end_index;

        let tag = parsed.name.as_str();
        if let Some(visible) = visible.as_mut() {
            visible.tag(tag, parsed.is_closing, parsed.self_closing);
        }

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
            if matches!(tag, "script" | "iframe" | "object" | "applet" | "frameset") {
                external_resources_blocked = true;
            }
            if !parsed.self_closing {
                dropped_tag = Some(parsed.name);
            }
            continue;
        }

        if tag == "link" {
            if handle_link_tag(
                &parsed.attrs,
                &mut inliner,
                &mut out,
                &mut external_resources_blocked,
            ) {
                continue;
            }
            continue;
        }

        if is_dropped_void_tag(tag) {
            if matches!(tag, "embed" | "frame") {
                external_resources_blocked = true;
            }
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

        if tag == "body" {
            // `</head>` may be left out.
            in_head = false;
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
            if let Some(clean_val) = sanitize_attribute(
                tag,
                attr_name,
                attr_val.as_deref(),
                base_dir,
                &mut inliner,
                &mut external_resources_blocked,
            ) {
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

    let has_passage = visible
        .zip(passage)
        .and_then(|(visible, passage)| visible.place(&out, passage))
        .map(|at| out.insert_str(at, &format!("<span id=\"{PASSAGE_ID}\"></span>")))
        .is_some();

    if !head_injected {
        let mut wrapped = String::with_capacity(out.len() + 384);
        wrapped.push_str("<!DOCTYPE html><html><head>");
        inject_security_head(&mut wrapped);
        wrapped.push_str("</head><body>");
        wrapped.push_str(&out);
        wrapped.push_str("</body></html>");
        return SanitizedHtml {
            html: wrapped,
            match_count,
            has_first_hit,
            has_passage,
            external_resources_blocked,
        };
    }

    SanitizedHtml {
        html: out,
        match_count,
        has_first_hit,
        has_passage,
        external_resources_blocked,
    }
}

/// The text that the browser shows, and where each run of it was written.
#[derive(Default)]
struct VisibleText {
    text: String,
    /// Byte offset of a run in `text`, and in the output.
    runs: Vec<(usize, usize)>,
    /// Elements around the parser whose text is not shown as text.
    hidden: usize,
}

impl VisibleText {
    fn push(&mut self, decoded: &str, out_at: usize) {
        if self.hidden == 0 {
            self.runs.push((self.text.len(), out_at));
            self.text.push_str(decoded);
        }
    }

    fn tag(&mut self, tag: &str, closing: bool, self_closing: bool) {
        // An anchor inside these would be shown as text, or break them.
        if matches!(
            tag,
            "template" | "textarea" | "select" | "xmp" | "noembed" | "noframes" | "svg" | "math"
        ) {
            if closing {
                self.hidden = self.hidden.saturating_sub(1);
            } else if !self_closing {
                self.hidden += 1;
            }
        }
        // The end of a block, a list item, or a table cell is white space.
        if is_block_tag(tag) {
            self.text.push(' ');
        }
    }

    /// The place in `out` where `passage` begins.
    fn place(&self, out: &str, passage: &str) -> Option<usize> {
        let at = find_passage(&self.text, passage)?;
        let run = self.runs.partition_point(|&(from, _)| from <= at);
        let &(from, out_at) = self.runs.get(run.checked_sub(1)?)?;
        let before = self.text.get(from..at)?.chars().count();
        Some(out_at + emitted_offset(out.get(out_at..)?, before))
    }
}

/// The byte offset in `emitted`, which is escaped text and `<mark>` tags, of
/// the character that follows `chars` characters of text.
fn emitted_offset(emitted: &str, mut chars: usize) -> usize {
    let mut at = 0;
    while let Some(next) = emitted[at..].chars().next() {
        let skip_to = |end: char| {
            emitted[at..]
                .find(end)
                .map_or(emitted.len() - at, |found| found + 1)
        };
        at += match next {
            '<' => skip_to('>'),
            _ if chars == 0 => break,
            '&' => {
                chars -= 1;
                skip_to(';')
            }
            _ => {
                chars -= 1;
                next.len_utf8()
            }
        };
    }
    at
}

fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "br"
            | "caption"
            | "dd"
            | "details"
            | "dialog"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "ul"
    )
}

fn inject_security_head(out: &mut String) {
    out.push_str("<meta charset=\"utf-8\">");
    out.push_str("<meta http-equiv=\"Content-Security-Policy\" content=\"");
    out.push_str(PREVIEW_HTML_META_CSP);
    out.push_str("\">");
    out.push_str(BASE_TYPOGRAPHY_STYLE_TAG);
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
fn sanitize_attribute(
    tag: &str,
    attr_name: &str,
    value: Option<&str>,
    base_dir: Option<&Path>,
    inliner: &mut LocalAssetInliner,
    external_resources_blocked: &mut bool,
) -> Option<Option<String>> {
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
    // A fragment leads to an `id` or a `name`: the anchor's name is ours.
    if matches!(attr_name, "id" | "name") && raw_val == PASSAGE_ID {
        return None;
    }

    if attr_name == "style" {
        let (cleaned, blocked) = sanitize_css_with_inliner(&raw_val, base_dir, inliner);
        *external_resources_blocked |= blocked;
        if cleaned.trim().is_empty() {
            return None;
        }
        return Some(Some(cleaned));
    }

    if matches!(
        attr_name,
        "href" | "src" | "poster" | "data" | "cite" | "xlink:href"
    ) {
        return sanitize_url_attribute(
            tag,
            attr_name,
            &raw_val,
            base_dir,
            inliner,
            external_resources_blocked,
        )
        .map(Some);
    }

    Some(Some(raw_val))
}

fn is_remote_scheme(scheme_check: &str) -> bool {
    scheme_check.starts_with("http:")
        || scheme_check.starts_with("https:")
        || scheme_check.starts_with("//")
}

fn normalized_scheme_check(raw_url: &str) -> String {
    raw_url
        .trim()
        .chars()
        .filter(|ch| !ch.is_ascii_control() && !ch.is_whitespace())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn handle_link_tag(
    attrs: &[(String, Option<String>)],
    inliner: &mut LocalAssetInliner,
    out: &mut String,
    external_resources_blocked: &mut bool,
) -> bool {
    let mut rel_tokens: Vec<String> = Vec::new();
    let mut href: Option<String> = None;
    for (name, val) in attrs {
        if name == "rel"
            && let Some(v) = val
        {
            for tok in decode_html_entities(v).split_whitespace() {
                rel_tokens.push(tok.to_ascii_lowercase());
            }
        } else if name == "href"
            && let Some(v) = val
        {
            href = Some(decode_html_entities(v));
        }
    }
    let Some(href_val) = href else {
        return false;
    };
    let is_stylesheet = rel_tokens.iter().any(|t| t == "stylesheet");
    let scheme_check = normalized_scheme_check(&href_val);

    if is_remote_scheme(&scheme_check) {
        if is_stylesheet
            || rel_tokens
                .iter()
                .any(|t| matches!(t.as_str(), "preload" | "modulepreload"))
        {
            *external_resources_blocked = true;
        }
        return false;
    }

    if is_stylesheet && let Some((css, blocked)) = inliner.inline_stylesheet(&href_val) {
        *external_resources_blocked |= blocked;
        if !css.trim().is_empty() {
            out.push_str("<style data-seeky-inlined-css>");
            out.push_str(&css);
            out.push_str("</style>");
            return true;
        }
    }

    false
}

fn sanitize_url_attribute(
    tag: &str,
    attr_name: &str,
    raw_url: &str,
    base_dir: Option<&Path>,
    inliner: &mut LocalAssetInliner,
    external_resources_blocked: &mut bool,
) -> Option<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Strip ASCII control characters and whitespace when checking the scheme
    // (defeats `java\tscript:` or `\x00javascript:`).
    let scheme_check = normalized_scheme_check(trimmed);

    if is_remote_scheme(&scheme_check) {
        // Plain outbound `<a href>` / `<area href>` hyperlinks do not affect
        // visual rendering, so only media/resource attributes flip the flag.
        if matches!(attr_name, "src" | "poster" | "data")
            && matches!(tag, "img" | "source" | "video" | "audio" | "track")
        {
            *external_resources_blocked = true;
        }
        return None;
    }

    if scheme_check.starts_with("javascript:")
        || scheme_check.starts_with("vbscript:")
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

    // Inline local sibling raster images for `<img>` strictly within `base_dir`.
    if tag == "img"
        && attr_name == "src"
        && let Some(dir) = base_dir
        && let Some(data_uri) = inliner.inline_raster_image(dir, trimmed)
    {
        return Some(data_uri);
    }

    // Any other relative URL could attempt a local/origin fetch; drop it.
    None
}

/// Sanitize CSS text inside `<style>` or `style="..."` by removing `@import`,
/// legacy `expression(...)`, and any `url(...)` that is not a safe `data:` URI
/// or a bounded, directory-contained local raster image. Also neutralizes
/// `</style` breakout sequences.
fn sanitize_css_with_inliner(
    css: &str,
    asset_dir: Option<&Path>,
    inliner: &mut LocalAssetInliner,
) -> (String, bool) {
    let mut out = String::with_capacity(css.len());
    let mut blocked_external = false;
    let lower = css.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let len = css.len();
    let mut i = 0usize;

    while i < len {
        // Neutralize `</` inside CSS so inlined stylesheets can never break out
        // of `<style>...</style>`.
        if css[i..].starts_with("</") {
            out.push_str("<\\/");
            i += 2;
            continue;
        }

        // Inside `<svg>` a browser reads markup inside `<style>`, so no other
        // `<` may start a tag either. `width<600px` stays as it is.
        if css.as_bytes()[i] == b'<'
            && css
                .as_bytes()
                .get(i + 1)
                .is_some_and(|&next| next.is_ascii_alphabetic() || next == b'!' || next == b'?')
        {
            out.push_str("\\3C ");
            i += 1;
            continue;
        }

        // Strip @import ... ; (or until newline/EOF)
        if lower[i..].starts_with("@import") {
            blocked_external = true;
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
            } else if is_remote_scheme(&normalized_scheme_check(inner)) {
                blocked_external = true;
                out.push_str("none");
            } else if let Some(dir) = asset_dir
                && let Some(data_uri) = inliner.inline_raster_image(dir, inner)
            {
                out.push_str("url(\"");
                out.push_str(&data_uri);
                out.push_str("\")");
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

    (out, blocked_external)
}

struct LocalAssetInliner {
    canonical_root: Option<PathBuf>,
    css_bytes_remaining: usize,
    img_bytes_remaining: usize,
}

impl LocalAssetInliner {
    fn new(base_dir: Option<&Path>) -> Self {
        let canonical_root = base_dir.and_then(|dir| std::fs::canonicalize(dir).ok());
        Self {
            canonical_root,
            css_bytes_remaining: MAX_INLINED_CSS_TOTAL_BYTES,
            img_bytes_remaining: MAX_INLINED_IMAGE_TOTAL_BYTES,
        }
    }

    fn resolve_contained(&self, relative_to: &Path, raw_url: &str) -> Option<PathBuf> {
        let root = self.canonical_root.as_ref()?;
        let stripped = raw_url.trim().split(['?', '#']).next()?.trim();
        if stripped.is_empty() {
            return None;
        }
        let decoded = percent_decode_utf8(stripped);
        let check = normalized_scheme_check(&decoded);
        // Reject any URL scheme, protocol-relative URL, or root/drive-anchored path.
        if check.starts_with("//")
            || check.starts_with('/')
            || check.starts_with('\\')
            || check.contains(':')
        {
            return None;
        }

        let mut clean_rel = PathBuf::new();
        for comp in Path::new(&decoded).components() {
            match comp {
                Component::Normal(part) => clean_rel.push(part),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        if clean_rel.as_os_str().is_empty() {
            return None;
        }

        let candidate = relative_to.join(clean_rel);
        let canonical = std::fs::canonicalize(&candidate).ok()?;
        if !canonical.starts_with(root) || !canonical.is_file() {
            return None;
        }
        Some(canonical)
    }

    fn inline_stylesheet(&mut self, href: &str) -> Option<(String, bool)> {
        if self.css_bytes_remaining == 0 {
            return None;
        }
        let root = self.canonical_root.clone()?;
        let canonical = self.resolve_contained(&root, href)?;
        // Only inline `.css` stylesheets.
        let ext = canonical.extension()?.to_str()?.to_ascii_lowercase();
        if ext != "css" {
            return None;
        }
        let limit = MAX_INLINED_CSS_FILE_BYTES.min(self.css_bytes_remaining);
        let bytes = read_file_within_limit(&canonical, limit)?;
        self.css_bytes_remaining = self.css_bytes_remaining.saturating_sub(bytes.len());
        let decoded = crate::read::decode(&bytes).ok()?.text;
        let css_dir = canonical.parent();
        Some(sanitize_css_with_inliner(&decoded, css_dir, self))
    }

    fn inline_raster_image(&mut self, relative_to: &Path, raw_src: &str) -> Option<String> {
        if self.img_bytes_remaining == 0 {
            return None;
        }
        let canonical = self.resolve_contained(relative_to, raw_src)?;
        let mime = safe_raster_mime_for_path(&canonical)?;
        let limit = MAX_INLINED_IMAGE_FILE_BYTES.min(self.img_bytes_remaining);
        let bytes = read_file_within_limit(&canonical, limit)?;
        self.img_bytes_remaining = self.img_bytes_remaining.saturating_sub(bytes.len());
        let encoded = encode_base64(&bytes);
        Some(format!("data:{mime};base64,{encoded}"))
    }
}

fn safe_raster_mime_for_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "avif" => Some("image/avif"),
        // SVG and non-raster files are intentionally excluded.
        _ => None,
    }
}

fn read_file_within_limit(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    if let Ok(meta) = file.metadata()
        && meta.len() > limit as u64
    {
        return None;
    }
    let mut buf = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut buf).ok()?;
    if buf.len() > limit {
        return None;
    }
    Some(buf)
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let (chunks, remainder) = input.as_chunks::<3>();
    for &[a, b, c] in chunks {
        let n = ((a as u32) << 16) | ((b as u32) << 8) | (c as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
    }
    match remainder {
        [a] => {
            let n = (*a as u32) << 16;
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push('=');
            out.push('=');
        }
        [a, b] => {
            let n = ((*a as u32) << 16) | ((*b as u32) << 8);
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
            out.push('=');
        }
        _ => {}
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
    marker: &Marker,
    out: &mut String,
    match_count: &mut u32,
    has_first_hit: &mut bool,
) {
    if text.is_empty() {
        return;
    }
    let remaining = MAX_HTML_HIGHLIGHTS.saturating_sub(*match_count as usize);
    if remaining == 0 {
        out.push_str(&escape_html_text(text));
        return;
    }

    let chars: Vec<char> = text.chars().collect();
    let ranges = marker.ranges(&chars, remaining);
    if ranges.is_empty() {
        out.push_str(&escape_html_text(text));
        return;
    }

    let mut cursor = 0usize;
    for (start, end) in ranges {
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

        let marks = [mark("orcamento")];
        let (clean, count, has_first) = sanitize_and_highlight_html(html, &marks);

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

    fn mark(text: &str) -> Mark {
        Mark {
            text: text.into(),
            start: false,
        }
    }

    // SPEC-0002-R67, R76
    #[test]
    fn html_preview_marks_a_plural_and_no_part_of_a_word() {
        let marks = [mark("contratos"), mark("ata")];
        let (clean, count, _) =
            sanitize_and_highlight_html("<p>Os Contratos, o atacado e a data.</p>", &marks);
        assert_eq!(count, 1);
        assert!(
            clean.contains(">Contratos</mark>, o atacado e a data."),
            "{clean}"
        );
    }

    fn anchored(html: &str, marks: &[Mark], passage: &str) -> SanitizedHtml {
        sanitize_and_highlight_html_with_base(html, marks, Some(passage), None)
    }

    const ANCHOR: &str = "<span id=\"seeky-passage\"></span>";

    /// What follows the one anchor, without tags.
    fn text_after_the_anchor(clean: &str) -> String {
        assert_eq!(clean.matches(ANCHOR).count(), 1, "{clean}");
        let after = clean.split_once(ANCHOR).expect("anchor").1;
        after
            .split('<')
            .enumerate()
            .map(|(n, piece)| {
                if n == 0 {
                    piece
                } else {
                    piece.split_once('>').map_or("", |(_, text)| text)
                }
            })
            .collect()
    }

    // SPEC-0002-R81
    #[test]
    fn the_html_preview_anchors_the_passage() {
        // Only the visible text counts: the title, a style, and a template say
        // the same words earlier. The passage crosses blocks and tags, has an
        // entity and a mark, and `</head>` is left out.
        let html = "<html><head><title>Goods arrive in May</title><style>p::after{content:'goods arrive'}</style><body>\
            <template>the goods arrive in may &lt;soon&gt;</template>\
            <p>Intro &amp; more.</p><ul><li>The <b>goods</b> arrive</li><li>in M&aacute;y &lt;soon&gt;</li></ul></body></html>";
        let passage = "the goods arrive in may <soon>";

        let plain = anchored(html, &[], passage);
        assert!(plain.has_passage);
        assert_eq!(
            text_after_the_anchor(&plain.html),
            "The goods arrivein Máy &lt;soon&gt;"
        );

        // Inside a mark, and after other marks of the same run of text.
        let marked = anchored(
            "<p>needle before needle after</p>",
            &[mark("needle")],
            "before",
        );
        assert!(marked.has_passage);
        assert!(
            marked
                .html
                .contains(&format!("needle</mark> {ANCHOR}before <mark")),
            "{}",
            marked.html
        );
        let inside = anchored("<p>a &lt; b needle</p>", &[mark("needle")], "needle");
        assert!(
            inside.html.contains(&format!("{ANCHOR}needle</mark>")),
            "{}",
            inside.html
        );

        // A stray `<` is visible text.
        let stray = anchored("<p>if a < b then stop</p>", &[], "a < b then");
        assert!(stray.has_passage);
        assert!(text_after_the_anchor(&stray.html).starts_with("a &lt; b then"));

        // An anchor of the document itself does not survive, in any form.
        let own = "<p id=\"seeky-passage\">top</p><a name='seeky-passage'>x</a>\
            <div id=seeky&#45;passage>y</div>\
            <svg><style><i id=\"seeky-passage\">z</i></style></svg><p>the goods</p>";
        let clean = anchored(own, &[], "the goods");
        assert!(
            clean.html.contains("<a>x</a><div>y</div>"),
            "{}",
            clean.html
        );
        // Inside `<svg>` a browser would read the style as markup.
        assert!(!clean.html.contains("<i "), "{}", clean.html);
        assert_eq!(text_after_the_anchor(&clean.html), "the goods");
    }

    // SPEC-0002-R81
    #[test]
    fn a_passage_that_is_not_found_leaves_the_first_mark() {
        let html = "<html><head><title>T</title></head><body><p>a needle here</p></body></html>";
        let marks = [mark("needle")];
        let without = sanitize_and_highlight_html_with_base(html, &marks, None, None);
        for passage in ["words that are not there", "", "  "] {
            let result = anchored(html, &marks, passage);
            assert_eq!(result, without, "{passage:?}");
            assert!(!result.has_passage);
            assert!(result.has_first_hit);
        }
    }

    // SPEC-0002-R81, SPEC-0014-R138: the screen passes the same file.
    #[test]
    fn the_passage_is_found_by_the_shared_examples() {
        let examples: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/preview-passage/examples.json"
        ))
        .expect("examples");
        let examples = examples.as_array().expect("a list");
        assert!(!examples.is_empty());
        for example in examples {
            let name = example["name"].as_str().expect("name");
            let body: String = example["blocks"]
                .as_array()
                .expect("blocks")
                .iter()
                .map(|block| format!("<p>{}</p>", block.as_str().expect("block")))
                .collect();
            let passage = example["passage"].as_str().expect("passage");
            let result = anchored(&body, &[], passage);
            match example["found"].as_str() {
                Some(found) => {
                    assert!(result.has_passage, "{name}");
                    let after = text_after_the_anchor(&result.html);
                    assert!(after.starts_with(found), "{name}: {after}");
                }
                None => {
                    assert!(!result.has_passage, "{name}");
                    assert!(!result.html.contains(ANCHOR), "{name}");
                }
            }
        }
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
            let (clean, _, _) = sanitize_and_highlight_html(sample, &[mark("hello")]);
            assert!(clean.contains(PREVIEW_HTML_META_CSP));
            assert!(
                anchored(sample, &[], "hello")
                    .html
                    .contains(PREVIEW_HTML_META_CSP)
            );
        }
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let unique = format!(
                "seeky_html_preview_{}_{}_{}",
                name,
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let path = std::env::temp_dir().join(unique);
            std::fs::create_dir_all(&path).expect("create temp test dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    // SPEC-0002-R67
    #[test]
    fn html_preview_inlines_local_css_and_raster_images_within_parent_dir() {
        let dir = TestDir::new("inline");
        let assets = dir.path().join("assets");
        std::fs::create_dir_all(&assets).expect("mkdir assets");

        // Minimal 1x1 PNG bytes.
        let png_bytes: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00];
        std::fs::write(assets.join("hero.png"), png_bytes).expect("write hero.png");
        std::fs::write(assets.join("bg.jpg"), b"\xff\xd8\xff\xe0").expect("write bg.jpg");

        // Local stylesheet referencing a sibling raster image and attempting `</style>` breakout.
        std::fs::write(
            assets.join("theme.css"),
            ".hero { color: #b45309; background: url('bg.jpg'); } /* </style><script>x</script> */",
        )
        .expect("write theme.css");

        let html_path = dir.path().join("page.html");
        std::fs::write(
            &html_path,
            r#"<!DOCTYPE html>
            <html>
            <head>
              <link rel="stylesheet" href="./assets/theme.css?v=1">
            </head>
            <body>
              <h1 class="hero">Hello Local</h1>
              <img src="assets/hero.png" alt="Hero">
            </body>
            </html>"#,
        )
        .expect("write page.html");

        let preview = read_html_preview(&html_path, &[mark("local")], None, None)
            .expect("html preview must succeed");
        assert!(preview.html.contains("<style data-seeky-inlined-css>"));
        assert!(preview.html.contains(".hero { color: #b45309;"));
        assert!(preview.html.contains("data:image/jpeg;base64,"));
        assert!(preview.html.contains("data:image/png;base64,"));
        assert!(!preview.html.contains("</style><script>"));
        assert!(preview.html.contains("<\\/style>"));
        assert!(!preview.external_resources_blocked);
        assert_eq!(preview.match_count, 1);
    }

    // SPEC-0002-R67
    #[test]
    fn html_preview_rejects_path_traversal_svg_and_oversized_local_assets() {
        let outer = TestDir::new("reject");
        let inner = outer.path().join("doc");
        std::fs::create_dir_all(&inner).expect("mkdir doc");

        // Sibling files outside `doc/` that must never be readable via `..`.
        std::fs::write(outer.path().join("secret.css"), "body { color: red; }")
            .expect("write secret.css");
        std::fs::write(outer.path().join("secret.png"), b"\x89PNG\r\n\x1a\n")
            .expect("write secret.png");

        // Local SVG and oversized CSS/image inside `doc/`.
        std::fs::write(
            inner.join("vector.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
        )
        .expect("write vector.svg");
        std::fs::write(
            inner.join("huge.css"),
            "a{}".repeat(MAX_INLINED_CSS_FILE_BYTES / 2),
        )
        .expect("write huge.css");
        std::fs::write(
            inner.join("huge.png"),
            vec![0u8; MAX_INLINED_IMAGE_FILE_BYTES + 64],
        )
        .expect("write huge.png");

        let html_path = inner.join("index.html");
        std::fs::write(
            &html_path,
            r#"<!DOCTYPE html>
            <html>
            <head>
              <link rel="stylesheet" href="../secret.css">
              <link rel="stylesheet" href="huge.css">
            </head>
            <body>
              <img src="../secret.png" alt="escape">
              <img src="vector.svg" alt="svg">
              <img src="huge.png" alt="huge">
            </body>
            </html>"#,
        )
        .expect("write index.html");

        let preview = read_html_preview(&html_path, &[], None, None).expect("preview");
        assert!(!preview.html.contains("color: red"));
        assert!(!preview.html.contains("data:image/png"));
        assert!(!preview.html.contains("data:image/svg"));
        assert!(!preview.html.contains("<style data-seeky-inlined-css>"));
        assert!(!preview.external_resources_blocked);
    }

    // SPEC-0002-R67
    #[test]
    fn html_sanitizer_flags_external_resources_without_false_positives_on_links() {
        // Plain local HTML with an outbound `<a href>` link must NOT set the flag.
        let plain_with_link = r#"<html><head><link rel="canonical" href="https://example.com/page"></head>
            <body><p>Read <a href="https://example.com">docs</a>.</p></body></html>"#;
        let plain = sanitize_and_highlight_html_with_base(plain_with_link, &[], None, None);
        assert!(
            !plain.external_resources_blocked,
            "plain outbound <a href> and rel=canonical must not flip external_resources_blocked"
        );

        // External CDN script (e.g. Tailwind Play CDN) sets the flag.
        let with_script = r#"<html><head><script src="https://cdn.example/tw.js"></script></head><body>Hi</body></html>"#;
        assert!(
            sanitize_and_highlight_html_with_base(with_script, &[], None, None)
                .external_resources_blocked
        );

        // External stylesheet sets the flag.
        let with_remote_css = r#"<html><head><link rel="stylesheet" href="https://fonts.example/css"></head><body>Hi</body></html>"#;
        assert!(
            sanitize_and_highlight_html_with_base(with_remote_css, &[], None, None)
                .external_resources_blocked
        );

        // Remote CSS url(...) sets the flag.
        let with_remote_bg = r#"<html><body><div style="background-image: url('https://cdn.example/bg.png')">Hi</div></body></html>"#;
        assert!(
            sanitize_and_highlight_html_with_base(with_remote_bg, &[], None, None)
                .external_resources_blocked
        );

        // Remote <img src> sets the flag.
        let with_remote_img = r#"<html><body><img src="https://cdn.example/a.png"></body></html>"#;
        assert!(
            sanitize_and_highlight_html_with_base(with_remote_img, &[], None, None)
                .external_resources_blocked
        );
    }

    // SPEC-0002-R67
    #[test]
    fn html_sanitizer_injects_low_specificity_typographic_fallback() {
        let html = r#"<html><head><style>body { font-family: Georgia, serif; }</style></head><body><p>Text</p></body></html>"#;
        let result = sanitize_and_highlight_html_with_base(html, &[], None, None);
        let base_pos = result
            .html
            .find("<style data-seeky-base>:where(html,body){")
            .expect("base fallback style must be injected");
        let author_pos = result
            .html
            .find("font-family: Georgia, serif;")
            .expect("author style must be preserved");
        assert!(
            base_pos < author_pos,
            "base fallback must appear before author styles"
        );
    }
}
