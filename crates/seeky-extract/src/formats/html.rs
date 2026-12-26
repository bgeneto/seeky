//! HTML and MHTML/MHTM structure (SPEC-0008 §5.2, Appendix B).
//!
//! Visible text only: `script`, `style`, `noscript`, and comments are dropped,
//! headings become `Heading`, list items `ListItem`, table cells `TableCell`,
//! `<title>` a `Title`, and `<pre>` a `Code` block. RFC 2557 MHTML/MHTM MIME
//! envelopes are unwrapped before HTML parsing, skipping non-HTML subresources
//! before transfer decoding. The same `build_html` routine converts an EPUB
//! spine item and a `text/html` mail body.

use crate::blocks::Builder;
use crate::formats::mime;
use crate::read::{EncodingHint, read_text_with_hint};
use crate::xml::{Event, Events, local_name};
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor, ParseStage,
};
use std::path::Path;

const MAX_MULTIPART_DEPTH: usize = 4;
const MIN_PART_INSPECT_LIMIT: usize = 4_096;

/// The HTML extractor.
pub(crate) struct HtmlExtractor;

impl Extractor for HtmlExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Html
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let decoded = read_text_with_hint(input.path, limits, cancel, EncodingHint::Html)?;
        let mut builder = Builder::new(DocumentFormat::Html, limits.max_chars);
        builder.set_bytes_read(decoded.bytes_read);
        builder.add_lossy_replacements(decoded.lossy_replacements);
        let is_mhtml_ext = has_mhtml_extension(input.path);
        let text_blocks = match detect_mhtml_envelope(&decoded.text, is_mhtml_ext)? {
            Some(envelope) => extract_mhtml(&mut builder, envelope, limits, cancel)?,
            None => build_html(&mut builder, &decoded.text)?.text_blocks,
        };
        if text_blocks == 0 && !(is_mhtml_ext && decoded.text.trim().is_empty()) {
            builder.mark_image_only();
        }
        crate::registry::finish(builder, limits, cancel)
    }
}

/// What [`build_html`] saw, so an image-only or empty body is distinguishable.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HtmlOutcome {
    /// Blocks that carried text.
    pub text_blocks: u32,
    /// Attachments or objects that were skipped rather than opened.
    pub skipped_objects: u32,
    /// Whether a non-empty `<title>` block was emitted.
    pub has_title: bool,
}

enum MhtmlEnvelope<'a> {
    Multipart {
        boundary: String,
        start_cid: Option<String>,
        subject: String,
        body: &'a str,
    },
    SingleHtml {
        content_type: String,
        transfer: String,
        subject: String,
        body: &'a str,
    },
}

struct MhtmlHtmlPart<'a> {
    content_id: Option<String>,
    content_type: String,
    transfer: String,
    body: &'a str,
}

fn has_mhtml_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mhtml") || ext.eq_ignore_ascii_case("mhtm"))
}

fn is_html_media_type(media_type: &str) -> bool {
    matches!(media_type, "text/html" | "application/xhtml+xml")
}

fn normalize_content_id(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_string()
}

fn detect_mhtml_envelope<'a>(
    text: &'a str,
    is_mhtml_ext: bool,
) -> Result<Option<MhtmlEnvelope<'a>>, ExtractError> {
    if let Some((headers, body)) = mime::split_headers(text) {
        let ct_raw = mime::header_value(&headers, "content-type").unwrap_or_default();
        let ct_lower = ct_raw.to_ascii_lowercase();
        let media_type = ct_lower.split(';').next().unwrap_or("").trim();
        let has_mime_version = mime::header_value(&headers, "mime-version").is_some();
        let subject = mime::header_value(&headers, "subject")
            .unwrap_or_default()
            .to_string();

        if media_type.starts_with("multipart/") {
            let Some(boundary) = mime::boundary_of(ct_raw) else {
                return Err(ExtractError::Malformed {
                    format: DocumentFormat::Html,
                    stage: ParseStage::Parse,
                });
            };
            let start_cid = mime::param_value(ct_raw, "start")
                .map(|cid| normalize_content_id(&cid))
                .filter(|cid| !cid.is_empty());
            return Ok(Some(MhtmlEnvelope::Multipart {
                boundary,
                start_cid,
                subject,
                body,
            }));
        }

        if has_mime_version && is_html_media_type(media_type) {
            let transfer = mime::header_value(&headers, "content-transfer-encoding")
                .unwrap_or_default()
                .to_string();
            return Ok(Some(MhtmlEnvelope::SingleHtml {
                content_type: ct_raw.to_string(),
                transfer,
                subject,
                body,
            }));
        }
    }

    if is_mhtml_ext && !text.trim().is_empty() && !looks_like_plain_html(text) {
        return Err(ExtractError::Malformed {
            format: DocumentFormat::Html,
            stage: ParseStage::Parse,
        });
    }

    Ok(None)
}

fn looks_like_plain_html(text: &str) -> bool {
    let trimmed = text.trim_start();
    if !trimmed.starts_with('<') {
        return false;
    }
    let prefix_end = trimmed
        .char_indices()
        .nth(256)
        .map_or(trimmed.len(), |(idx, _)| idx);
    let head = trimmed[..prefix_end].to_ascii_lowercase();
    [
        "<!doctype",
        "<html",
        "<head",
        "<body",
        "<title",
        "<p",
        "<div",
        "<h1",
        "<h2",
        "<h3",
        "<article",
        "<section",
    ]
    .iter()
    .any(|tag| head.contains(tag))
}

fn extract_mhtml(
    builder: &mut Builder,
    envelope: MhtmlEnvelope<'_>,
    limits: &ExtractLimits,
    cancel: &CancelToken,
) -> Result<u32, ExtractError> {
    let (subject, mut html_parts) = match envelope {
        MhtmlEnvelope::Multipart {
            boundary,
            start_cid,
            subject,
            body,
        } => {
            let max_parts = usize::try_from(limits.max_chars)
                .unwrap_or(usize::MAX)
                .max(MIN_PART_INSPECT_LIMIT);
            let mut parts = Vec::new();
            let mut inspected = 0usize;
            collect_mhtml_parts(
                body,
                &boundary,
                0,
                max_parts,
                &mut inspected,
                &mut parts,
                cancel,
            )?;
            if parts.is_empty() {
                return Err(ExtractError::Malformed {
                    format: DocumentFormat::Html,
                    stage: ParseStage::Parse,
                });
            }
            if let Some(ref start) = start_cid
                && let Some(pos) = parts
                    .iter()
                    .position(|part| part.content_id.as_deref() == Some(start.as_str()))
                && pos > 0
            {
                let root = parts.remove(pos);
                parts.insert(0, root);
            }
            (subject, parts)
        }
        MhtmlEnvelope::SingleHtml {
            content_type,
            transfer,
            subject,
            body,
        } => (
            subject,
            vec![MhtmlHtmlPart {
                content_id: None,
                content_type,
                transfer,
                body,
            }],
        ),
    };

    let mut total_blocks = 0u32;
    let mut any_title = false;
    for part in html_parts.drain(..) {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        if builder.is_truncated() {
            break;
        }
        let decoded_bytes = mime::decode_transfer_bytes(part.body, &part.transfer);
        let html = mime::decode_charset_bytes(&part.content_type, &decoded_bytes);
        let outcome = build_html(builder, &html)?;
        total_blocks = total_blocks.saturating_add(outcome.text_blocks);
        any_title |= outcome.has_title;
    }

    if !any_title && !builder.is_truncated() {
        let decoded_subject = mime::decode_rfc2047(&subject);
        let trimmed = decoded_subject.trim();
        if !trimmed.is_empty() {
            builder.block(BlockKind::Title, None, None, trimmed)?;
            total_blocks = total_blocks.saturating_add(1);
        }
    }

    Ok(total_blocks)
}

fn collect_mhtml_parts<'a>(
    body: &'a str,
    boundary: &str,
    depth: usize,
    max_parts: usize,
    inspected: &mut usize,
    out: &mut Vec<MhtmlHtmlPart<'a>>,
    cancel: &CancelToken,
) -> Result<(), ExtractError> {
    if depth >= MAX_MULTIPART_DEPTH {
        return Err(ExtractError::Malformed {
            format: DocumentFormat::Html,
            stage: ParseStage::Parse,
        });
    }
    for part in mime::split_parts(body, boundary) {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        *inspected = inspected.saturating_add(1);
        if *inspected > max_parts {
            return Err(ExtractError::Malformed {
                format: DocumentFormat::Html,
                stage: ParseStage::Parse,
            });
        }
        let Some((headers, part_body)) = mime::split_headers(part) else {
            continue;
        };
        let disposition = mime::header_value(&headers, "content-disposition")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if disposition.split(';').next().unwrap_or("").trim() == "attachment" {
            continue;
        }
        let ct_raw = mime::header_value(&headers, "content-type").unwrap_or_default();
        let ct_lower = ct_raw.to_ascii_lowercase();
        let media_type = ct_lower.split(';').next().unwrap_or("").trim();
        if media_type.starts_with("multipart/") {
            let Some(sub_boundary) = mime::boundary_of(ct_raw) else {
                return Err(ExtractError::Malformed {
                    format: DocumentFormat::Html,
                    stage: ParseStage::Parse,
                });
            };
            collect_mhtml_parts(
                part_body,
                &sub_boundary,
                depth + 1,
                max_parts,
                inspected,
                out,
                cancel,
            )?;
        } else if is_html_media_type(media_type) {
            let transfer = mime::header_value(&headers, "content-transfer-encoding")
                .unwrap_or_default()
                .to_string();
            let content_id = mime::header_value(&headers, "content-id")
                .map(normalize_content_id)
                .filter(|cid| !cid.is_empty());
            out.push(MhtmlHtmlPart {
                content_id,
                content_type: ct_raw.to_string(),
                transfer,
                body: part_body,
            });
        }
    }
    Ok(())
}

/// Extract the visible structure of an HTML fragment into `builder`.
pub(crate) fn build_html(builder: &mut Builder, html: &str) -> Result<HtmlOutcome, ExtractError> {
    let mut outcome = HtmlOutcome::default();
    let mut open = false;
    let mut in_title = false;
    let mut skip: Option<String> = None;
    for event in Events::new(html) {
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => {
                let local = local_name(name).to_ascii_lowercase();
                if skip.is_some() {
                    continue;
                }
                if matches!(local.as_str(), "script" | "style" | "noscript" | "template") {
                    if !self_closing {
                        skip = Some(local);
                    }
                    continue;
                }
                if local == "embed" {
                    // HTML5 void element: never has a closing `</embed>` tag.
                    outcome.skipped_objects = outcome.skipped_objects.saturating_add(1);
                    continue;
                }
                if matches!(local.as_str(), "object" | "iframe") {
                    outcome.skipped_objects = outcome.skipped_objects.saturating_add(1);
                    if !self_closing {
                        skip = Some(local);
                    }
                    continue;
                }
                if let Some(kind) = block_kind(&local, attrs) {
                    builder.begin(kind, None, None)?;
                    open = true;
                    in_title = kind == BlockKind::Title;
                } else if local == "br" {
                    builder.end()?;
                    open = false;
                    in_title = false;
                }
            }
            Event::End { name } => {
                let local = local_name(name).to_ascii_lowercase();
                if let Some(skipping) = skip.as_deref() {
                    if skipping == local {
                        skip = None;
                    }
                    continue;
                }
                if block_kind(&local, "").is_some() || matches!(local.as_str(), "br" | "hr") {
                    builder.end()?;
                    open = false;
                    in_title = false;
                }
            }
            Event::Text(text) => {
                if skip.is_some() {
                    continue;
                }
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if !open {
                    builder.begin(BlockKind::Paragraph, None, None)?;
                    open = true;
                    in_title = false;
                }
                builder.write(text.as_ref())?;
                outcome.text_blocks = outcome.text_blocks.saturating_add(1);
                if in_title {
                    outcome.has_title = true;
                }
            }
        }
    }
    builder.end()?;
    Ok(outcome)
}

fn block_kind(local: &str, attrs: &str) -> Option<BlockKind> {
    let _ = attrs;
    Some(match local {
        "title" => BlockKind::Title,
        "h1" => BlockKind::Heading { level: 1 },
        "h2" => BlockKind::Heading { level: 2 },
        "h3" => BlockKind::Heading { level: 3 },
        "h4" => BlockKind::Heading { level: 4 },
        "h5" => BlockKind::Heading { level: 5 },
        "h6" => BlockKind::Heading { level: 6 },
        "li" => BlockKind::ListItem,
        "td" | "th" => BlockKind::TableCell,
        "pre" => BlockKind::Code,
        "p" | "div" | "section" | "article" | "blockquote" | "tr" | "dt" | "dd" | "figcaption" => {
            BlockKind::Paragraph
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::Builder;

    fn build(html: &str) -> crate::blocks::RawDocument {
        let mut builder = Builder::new(DocumentFormat::Html, 1_000_000);
        build_html(&mut builder, html).expect("html");
        builder.finish().expect("raw")
    }

    // SPEC-0008-R2: script, style, and comments never reach the text.
    #[test]
    fn scripts_styles_and_comments_are_removed() {
        let raw = build(
            "<html><head><title>Doc</title><style>body{color:red}</style>\
             <script>var secret=1;</script></head><body>\
             <!-- a comment --><p>Visible &amp; clean</p></body></html>",
        );
        assert!(raw.text.contains("Visible & clean"), "text={:?}", raw.text);
        for forbidden in ["color:red", "secret", "comment", "<"] {
            assert!(!raw.text.contains(forbidden), "leaked {forbidden}");
        }
    }

    // SPEC-0008-R2: the document title is a Title block and headings keep
    // their level.
    #[test]
    fn title_and_heading_levels_are_preserved() {
        let raw = build("<title>Doc</title><h2>Section</h2><p>Body</p>");
        let kinds: Vec<BlockKind> = raw.blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds[0], BlockKind::Title);
        assert_eq!(kinds[1], BlockKind::Heading { level: 2 });
        assert_eq!(kinds[2], BlockKind::Paragraph);
    }

    // SPEC-0008-R2: list items and table cells are separate blocks.
    #[test]
    fn lists_and_tables_produce_their_own_kinds() {
        let raw =
            build("<ul><li>one</li><li>two</li></ul><table><tr><td>a</td><td>b</td></tr></table>");
        assert_eq!(
            raw.blocks
                .iter()
                .filter(|block| block.kind == BlockKind::ListItem)
                .count(),
            2
        );
        assert_eq!(
            raw.blocks
                .iter()
                .filter(|block| block.kind == BlockKind::TableCell)
                .count(),
            2
        );
    }

    // SPEC-0008-R2: an entity-only body still yields text.
    #[test]
    fn entities_are_decoded() {
        let raw = build("<p>Renova&#231;&#227;o &amp; termos</p>");
        assert!(
            raw.text.contains("Renovação & termos"),
            "text={:?}",
            raw.text
        );
    }

    // SPEC-0008-R2: a character written by its name is the character, also the
    // ones without width, which the reader keeps as when a file holds them.
    #[test]
    fn letters_written_by_name_are_read() {
        let raw = build(
            "<p>Renova&ccedil;&atilde;o e informa&ccedil;&otilde;es</p>\
             <p>d&eacute;j&agrave; tr&egrave;s &OElig;uvre, Stra&szlig;e &uuml;ber</p>\
             <p>&Atilde;&Ccedil;&Eacute;&Ouml;</p>\
             <p>&ldquo;a&rdquo; &mdash; 5&nbsp;&euro; &plusmn; 1&deg; &sect;2 &copy;</p>\
             <p>pa&shy;la&zwnj;vra&zwj;</p>",
        );
        assert_eq!(
            raw.text,
            "Renovação e informações\ndéjà très Œuvre, Straße über\nÃÇÉÖ\n\
             “a” — 5\u{A0}€ ± 1° §2 ©\npa\u{AD}la\u{200C}vra\u{200D}"
        );
    }

    // SPEC-0008-R2: what is not in the table stays as the file has it, and so
    // does a name without its `;`.
    #[test]
    fn an_unknown_name_stays_as_it_is_written() {
        let written = "&foo; &CCEDIL; &Amp; &nbsp2; &thetasymm; &; &eacute fim";
        assert_eq!(build(&format!("<p>{written}</p>")).text, written);
    }

    // SPEC-0008-R2: a body with no text is recorded as image-only material.
    #[test]
    fn image_only_body_still_reports_a_body() {
        let mut builder = Builder::new(DocumentFormat::Html, 1_000_000);
        let outcome = build_html(&mut builder, "<body><img src=\"a.png\"></body>").expect("html");
        let raw = builder.finish().expect("raw");
        assert_eq!(outcome.text_blocks, 0);
        assert_eq!(raw.blocks.len(), 0);
    }

    #[test]
    fn uppercase_tags_and_void_embed_or_self_closing_iframe_keep_visible_text() {
        let html = "<HTML><BODY><SCRIPT>secret_js()</SCRIPT><H1>Heading</H1><embed src=\"a.swf\"><iframe src=\"b.html\" /><P>Visible after embed</P></BODY></HTML>";
        let raw = build(html);
        assert!(
            !raw.text.contains("secret_js"),
            "uppercase SCRIPT must be skipped: {:?}",
            raw.text
        );
        assert!(
            raw.text.contains("Heading"),
            "uppercase H1 must be preserved: {:?}",
            raw.text
        );
        assert!(
            raw.text.contains("Visible after embed"),
            "void embed and self-closing iframe must not swallow following text: {:?}",
            raw.text
        );
    }

    struct ScratchDir(std::path::PathBuf);

    impl ScratchDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("seeky-html-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }

        fn path(&self, name: &str) -> std::path::PathBuf {
            self.0.join(name)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> std::path::PathBuf {
            let path = self.path(name);
            std::fs::write(&path, bytes).expect("write fixture");
            path
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn extract_file(path: &Path) -> Result<ExtractedDocument, ExtractError> {
        let input = ExtractInput {
            path,
            format: DocumentFormat::Html,
            class: seeky_core::FileClass::Document,
        };
        let limits = ExtractLimits::for_format(DocumentFormat::Html);
        HtmlExtractor.extract(&input, &limits, &CancelToken::new())
    }

    #[test]
    fn mhtml_extracts_quoted_printable_html_and_skips_base64_assets() {
        let scratch = ScratchDir::new("qp-assets");
        let payload = concat!(
            "From: <Saved by Blink>\r\n",
            "Snapshot-Content-Location: https://example.com/pt\r\n",
            "Subject: Arquivo Web\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/related; type=\"text/html\"; boundary=\"----=_NextPart_01\"\r\n",
            "\r\n",
            "------=_NextPart_01\r\n",
            "Content-Type: text/html; charset=\"utf-8\"\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n",
            "\r\n",
            "<html><head><title>Guia =C3=9Atil</title></head>",
            "<body><h1>Renova=C3=A7=C3=A3o</h1>",
            "<p>Conte=C3=BAdo em Portugu=C3=AAs =\r\ne Ingl=C3=AAs.</p></body></html>\r\n",
            "------=_NextPart_01\r\n",
            "Content-Type: text/css\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n",
            "\r\n",
            "body { color: #123456; content: \"cssnoise\"; }\r\n",
            "------=_NextPart_01\r\n",
            "Content-Type: image/png\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk\r\n",
            "------=_NextPart_01--\r\n",
        );
        let path = scratch.write("sample.mhtml", payload.as_bytes());
        let doc = extract_file(&path).expect("mhtml extracted");
        assert!(doc.text.contains("Guia Útil"), "text={:?}", doc.text);
        assert!(doc.text.contains("Renovação"), "text={:?}", doc.text);
        assert!(
            doc.text.contains("Conteúdo em Português e Inglês."),
            "text={:?}",
            doc.text
        );
        for noise in ["cssnoise", "iVBORw0KGgo", "NextPart", "=C3=A7"] {
            assert!(!doc.text.contains(noise), "leaked {noise}: {:?}", doc.text);
        }
    }

    #[test]
    fn mhtml_respects_start_content_id_and_extracts_iframe_html() {
        let scratch = ScratchDir::new("start-cid");
        let payload = concat!(
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/related; boundary=\"B\"; start=\"<main-doc>\"\r\n",
            "\r\n",
            "--B\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "Content-ID: <iframe-1>\r\n",
            "\r\n",
            "<p>Secondary iframe content</p>\r\n",
            "--B\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "Content-ID: <main-doc>\r\n",
            "\r\n",
            "<h1>Primary root document</h1>\r\n",
            "--B--\r\n",
        );
        let path = scratch.write("ordered.mhtm", payload.as_bytes());
        let doc = extract_file(&path).expect("mhtm extracted");
        let primary_pos = doc
            .text
            .find("Primary root document")
            .expect("primary root present");
        let iframe_pos = doc
            .text
            .find("Secondary iframe content")
            .expect("iframe present");
        assert!(
            primary_pos < iframe_pos,
            "start Content-ID must precede iframe: {:?}",
            doc.text
        );
    }

    #[test]
    fn mhtml_falls_back_to_subject_when_title_missing() {
        let scratch = ScratchDir::new("subject-fallback");
        let payload = concat!(
            "From: <Saved by Blink>\r\n",
            "Subject: =?utf-8?Q?Relat=C3=B3rio_Sem_Title?=\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/related; boundary=\"B\"\r\n",
            "\r\n",
            "--B\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<body><p>Body without title element.</p></body>\r\n",
            "--B--\r\n",
        );
        let path = scratch.write("notitle.mhtml", payload.as_bytes());
        let doc = extract_file(&path).expect("extracted");
        assert!(
            doc.blocks
                .iter()
                .any(|block| block.kind == BlockKind::Title),
            "expected Title block from Subject: {:?}",
            doc.blocks
        );
        assert!(
            doc.text.contains("Relatório Sem Title"),
            "text={:?}",
            doc.text
        );
    }

    #[test]
    fn mhtml_never_leaks_blink_from_header_or_boundaries() {
        let scratch = ScratchDir::new("no-leak");
        let payload = concat!(
            "From: <Saved by Blink>\r\n",
            "Snapshot-Content-Location: https://secret.example.invalid/private\r\n",
            "Date: Mon, 8 Dec 2026 00:00:00 -0000\r\n",
            "Subject: Clean Title\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/related; boundary=\"----=_Bound123\"\r\n",
            "\r\n",
            "------=_Bound123\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<html><head><title>Clean Title</title></head><body><p>Actual visible text.</p></body></html>\r\n",
            "------=_Bound123--\r\n",
            "epilogue marker should not appear\r\n",
        );
        let path = scratch.write("clean.mhtml", payload.as_bytes());
        let doc = extract_file(&path).expect("extracted");
        for forbidden in [
            "Saved by Blink",
            "Snapshot-Content-Location",
            "secret.example.invalid",
            "Bound123",
            "epilogue",
            "Mon, 8 Dec 2026",
        ] {
            assert!(
                !doc.text.contains(forbidden),
                "leaked {forbidden} into {:?}",
                doc.text
            );
        }
        assert!(doc.text.contains("Actual visible text."));
    }

    #[test]
    fn mhtml_malformed_or_missing_html_part_returns_malformed() {
        let scratch = ScratchDir::new("malformed");

        let no_html = concat!(
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/related; boundary=\"B\"\r\n",
            "\r\n",
            "--B\r\n",
            "Content-Type: image/png\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "AAAA\r\n",
            "--B--\r\n",
        );
        let path_no_html = scratch.write("no_html.mhtml", no_html.as_bytes());
        assert!(matches!(
            extract_file(&path_no_html),
            Err(ExtractError::Malformed {
                format: DocumentFormat::Html,
                ..
            })
        ));

        let missing_boundary = concat!(
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/related; type=\"text/html\"\r\n",
            "\r\n",
            "<body>orphan</body>\r\n",
        );
        let path_no_bound = scratch.write("no_boundary.mhtml", missing_boundary.as_bytes());
        assert!(matches!(
            extract_file(&path_no_bound),
            Err(ExtractError::Malformed {
                format: DocumentFormat::Html,
                ..
            })
        ));

        let garbage = scratch.write("garbage.mhtm", b"not mime headers and not html markup");
        assert!(matches!(
            extract_file(&garbage),
            Err(ExtractError::Malformed {
                format: DocumentFormat::Html,
                ..
            })
        ));
    }

    #[test]
    fn mhtml_image_only_html_marks_image_only() {
        let scratch = ScratchDir::new("image-only");
        let payload = concat!(
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/related; boundary=\"B\"\r\n",
            "\r\n",
            "--B\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<html><body><img src=\"cid:pic1\"></body></html>\r\n",
            "--B\r\n",
            "Content-Type: image/png\r\n",
            "Content-ID: <pic1>\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "AAAA\r\n",
            "--B--\r\n",
        );
        let path = scratch.write("imgonly.mhtml", payload.as_bytes());
        assert_eq!(
            extract_file(&path).expect_err("image only"),
            ExtractError::ImageOnly
        );
    }

    #[test]
    fn mhtml_over_32mib_cap_returns_too_large() {
        let scratch = ScratchDir::new("too-large");
        let path = scratch.path("huge.mhtml");
        let file = std::fs::File::create(&path).expect("create");
        let cap = ExtractLimits::for_format(DocumentFormat::Html).max_input_bytes;
        file.set_len(cap + 1).expect("set_len");
        assert_eq!(
            extract_file(&path).expect_err("too large"),
            ExtractError::TooLarge { limit_bytes: cap }
        );
    }
}
