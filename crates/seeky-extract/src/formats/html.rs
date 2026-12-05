//! HTML structure (SPEC-0008 §5.2, Appendix B).
//!
//! Visible text only: `script`, `style`, `noscript`, and comments are dropped,
//! headings become `Heading`, list items `ListItem`, table cells `TableCell`,
//! `<title>` a `Title`, and `<pre>` a `Code` block. The same routine converts an
//! EPUB spine item and a `text/html` mail body.

use crate::blocks::Builder;
use crate::read::read_text;
use crate::xml::{Event, Events, local_name};
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor,
};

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
        let decoded = read_text(input.path, limits, cancel)?;
        let mut builder = Builder::new(DocumentFormat::Html, limits.max_chars);
        builder.set_bytes_read(decoded.bytes_read);
        builder.add_lossy_replacements(decoded.lossy_replacements);
        let outcome = build_html(&mut builder, &decoded.text)?;
        if outcome.text_blocks == 0 {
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
}

/// Extract the visible structure of an HTML fragment into `builder`.
pub(crate) fn build_html(builder: &mut Builder, html: &str) -> Result<HtmlOutcome, ExtractError> {
    let mut outcome = HtmlOutcome::default();
    let mut open = false;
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
                } else if local == "br" {
                    builder.end()?;
                    open = false;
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
                }
                builder.write(text.as_ref())?;
                outcome.text_blocks = outcome.text_blocks.saturating_add(1);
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
}
