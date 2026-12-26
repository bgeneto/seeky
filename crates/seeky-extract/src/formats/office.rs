//! DOCX, PPTX, and ODT structure in body order (SPEC-0008 §5.2, Appendix B).
//!
//! All three are ZIP containers of XML, so they share the scanner in
//! [`crate::xml`] and the archive budget in [`crate::zip_support`]. A broken
//! container fails atomically: these formats never yield a partial document
//! (SPEC-0008-R4).

use crate::blocks::Builder;
use crate::xml::{Event, Events, attribute, local_name};
use crate::zip_support::{self, malformed};
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor, Locator,
};
use std::path::Path;
use std::time::Instant;

/// The DOCX extractor.
pub(crate) struct DocxExtractor;

impl Extractor for DocxExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Docx
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let mut builder = Builder::new(DocumentFormat::Docx, limits.max_chars);
        builder.set_deadline(Instant::now() + limits.deadline.mul_f64(0.85));
        builder.set_bytes_read(file_len(input.path));
        let mut archive = zip_support::open(input.path, DocumentFormat::Docx, limits)?;
        let body = zip_support::read_entry(
            &mut archive,
            "word/document.xml",
            DocumentFormat::Docx,
            limits,
        )?;

        // Headers and footers are boilerplate at the start of the document.
        let mut headers: Vec<String> = archive
            .file_names()
            .filter_map(|name| name.ok().map(std::borrow::Cow::into_owned))
            .filter(|name| {
                name.starts_with("word/header") && name.ends_with(".xml")
                    || name.starts_with("word/footer") && name.ends_with(".xml")
            })
            .collect();
        headers.sort();
        for name in headers {
            if builder.is_truncated() {
                break;
            }
            let part = zip_support::read_optional_entry(
                &mut archive,
                &name,
                DocumentFormat::Docx,
                limits,
            )?;
            let Some(part) = part else {
                continue;
            };
            build_body(&mut builder, &part, true, cancel)?;
        }
        build_body(&mut builder, &body, false, cancel)?;
        crate::registry::finish(builder, limits, cancel)
    }
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

fn heading_level(style: &str) -> Option<u8> {
    let lowered = style.to_ascii_lowercase();
    if lowered.starts_with("subtitle") {
        return Some(2);
    }
    if !lowered.starts_with("heading") && !lowered.starts_with("title") {
        return None;
    }
    let digits: String = lowered
        .chars()
        .skip_while(|character| !character.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    Some(digits.parse::<u8>().unwrap_or(1).clamp(1, 9))
}

fn is_code_style(style: &str) -> bool {
    let lowered = style.to_ascii_lowercase();
    lowered.contains("code") || lowered.contains("source") || lowered.contains("verbatim")
}

#[derive(Default)]
struct Paragraph {
    style: Option<String>,
    numbered: bool,
    code: bool,
    text: String,
    in_cell: bool,
}

/// Parse the paragraphs of one WordprocessingML part.
///
/// The scanner keeps white-space-only text: Word splits runs wherever the
/// formatting changes, so the space between two words is often a run of its
/// own (`<w:t xml:space="preserve"> </w:t>`), and dropping it glued the words
/// together. Only `w:t` text is read, so the white space between elements is
/// never part of a paragraph.
fn build_body(
    builder: &mut Builder,
    xml: &str,
    boilerplate: bool,
    cancel: &CancelToken,
) -> Result<(), ExtractError> {
    let mut paragraph: Option<Paragraph> = None;
    let mut in_text = false;
    let mut cell_depth = 0usize;
    for event in Events::new_preserving_whitespace(xml) {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        if builder.is_truncated() {
            break;
        }
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match local_name(name) {
                "p" => {
                    paragraph = Some(Paragraph {
                        in_cell: cell_depth > 0,
                        ..Paragraph::default()
                    });
                }
                "tbl" => {}
                "tc" => cell_depth = cell_depth.saturating_add(1),
                "pStyle" => {
                    if let Some(current) = paragraph.as_mut() {
                        current.style = attribute(attrs, "val").map(str::to_string);
                    }
                }
                "numPr" => {
                    if let Some(current) = paragraph.as_mut() {
                        current.numbered = true;
                    }
                }
                "rStyle" => {
                    if let Some(value) = attribute(attrs, "val")
                        && is_code_style(value)
                        && let Some(current) = paragraph.as_mut()
                    {
                        current.code = true;
                    }
                }
                "t" => in_text = !self_closing,
                "tab" | "br" => {
                    if let Some(current) = paragraph.as_mut() {
                        current.text.push(' ');
                    }
                }
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "p" => {
                    if let Some(current) = paragraph.take() {
                        emit(builder, &current, boilerplate)?;
                    }
                }
                "t" => in_text = false,
                "tc" => cell_depth = cell_depth.saturating_sub(1),
                _ => {}
            },
            Event::Text(text) => {
                if in_text && let Some(current) = paragraph.as_mut() {
                    current.text.push_str(text.as_ref());
                }
            }
        }
    }
    Ok(())
}

fn emit(
    builder: &mut Builder,
    paragraph: &Paragraph,
    boilerplate: bool,
) -> Result<(), ExtractError> {
    let text = paragraph.text.trim();
    if text.is_empty() {
        return Ok(());
    }
    let kind = if boilerplate {
        BlockKind::Boilerplate
    } else if paragraph.in_cell {
        BlockKind::TableCell
    } else if paragraph.code {
        BlockKind::Code
    } else if paragraph.numbered {
        BlockKind::ListItem
    } else if let Some(style) = paragraph.style.as_deref() {
        if style.eq_ignore_ascii_case("title") {
            BlockKind::Title
        } else if let Some(level) = heading_level(style) {
            BlockKind::Heading { level }
        } else {
            BlockKind::Paragraph
        }
    } else {
        BlockKind::Paragraph
    };
    builder.block(kind, None, None, text)
}

/// The ODT extractor.
pub(crate) struct OdtExtractor;

impl Extractor for OdtExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Odt
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let mut builder = Builder::new(DocumentFormat::Odt, limits.max_chars);
        builder.set_deadline(Instant::now() + limits.deadline.mul_f64(0.85));
        builder.set_bytes_read(file_len(input.path));
        let mut archive = zip_support::open(input.path, DocumentFormat::Odt, limits)?;
        zip_support::refuse_encrypted_odf(&mut archive, DocumentFormat::Odt, limits)?;
        // Detection already chose this format, from `mimetype` or, when a
        // re-zipped document lacks it, from the `content.xml` root
        // (SPEC-0008 §5.1).
        let content =
            zip_support::read_entry(&mut archive, "content.xml", DocumentFormat::Odt, limits)?;
        build_content(&mut builder, &content, cancel)?;
        crate::registry::finish(builder, limits, cancel)
    }
}

/// Parse the body of an ODT `content.xml`.
///
/// Character data goes through ODF white-space processing
/// ([`super::odf::push_odf_text`]): the space LibreOffice writes between two
/// formatted runs (`<text:span>A</text:span> <text:span>B</text:span>`) is a
/// white-space-only text node, and dropping it glued the words together. The
/// text of a paragraph is buffered and written when a paragraph opens or
/// closes, so the block boundaries are the ones the parser always produced.
fn build_content(
    builder: &mut Builder,
    xml: &str,
    cancel: &CancelToken,
) -> Result<(), ExtractError> {
    let mut list_depth = 0usize;
    let mut cell_depth = 0usize;
    let mut paragraph_depth = 0usize;
    let mut pending = String::new();
    let flush = |builder: &mut Builder, pending: &mut String| -> Result<(), ExtractError> {
        if !pending.is_empty() {
            builder.write(pending)?;
            pending.clear();
        }
        Ok(())
    };
    for event in Events::new_preserving_whitespace(xml) {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        if builder.is_truncated() {
            break;
        }
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match local_name(name) {
                "list" => list_depth = list_depth.saturating_add(1),
                "table-cell" => {
                    cell_depth = cell_depth.saturating_add(1);
                }
                "h" => {
                    let level = attribute(attrs, "outline-level")
                        .and_then(|value| value.parse::<u8>().ok())
                        .unwrap_or(1)
                        .clamp(1, 9);
                    flush(builder, &mut pending)?;
                    builder.begin(BlockKind::Heading { level }, None, None)?;
                    if !self_closing {
                        paragraph_depth = paragraph_depth.saturating_add(1);
                    }
                }
                "p" => {
                    let kind = if cell_depth > 0 {
                        BlockKind::TableCell
                    } else if list_depth > 0 {
                        BlockKind::ListItem
                    } else {
                        BlockKind::Paragraph
                    };
                    flush(builder, &mut pending)?;
                    builder.begin(kind, None, None)?;
                    if !self_closing {
                        paragraph_depth = paragraph_depth.saturating_add(1);
                    }
                }
                "s" => {
                    let count = attribute(attrs, "c")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, 64);
                    pending.push_str(&" ".repeat(count));
                }
                "tab" => pending.push('\t'),
                "line-break" => pending.push(' '),
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "list" => list_depth = list_depth.saturating_sub(1),
                "table-cell" => cell_depth = cell_depth.saturating_sub(1),
                "h" | "p" => {
                    flush(builder, &mut pending)?;
                    builder.end()?;
                    paragraph_depth = paragraph_depth.saturating_sub(1);
                }
                _ => {}
            },
            Event::Text(text) => {
                // Outside a paragraph, white space only separates elements.
                if paragraph_depth > 0 || !text.trim().is_empty() {
                    super::odf::push_odf_text(&mut pending, text.as_ref());
                }
            }
        }
    }
    flush(builder, &mut pending)?;
    builder.end()?;
    Ok(())
}

/// The PPTX extractor.
pub(crate) struct PptxExtractor;

impl Extractor for PptxExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Pptx
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let mut builder = Builder::new(DocumentFormat::Pptx, limits.max_chars);
        builder.set_deadline(Instant::now() + limits.deadline.mul_f64(0.85));
        builder.set_bytes_read(file_len(input.path));
        let mut archive = zip_support::open(input.path, DocumentFormat::Pptx, limits)?;
        let slides = numbered_parts(&archive, "ppt/slides/slide", ".xml");
        if slides.is_empty() {
            return Err(malformed(
                DocumentFormat::Pptx,
                seeky_core::ParseStage::Parse,
            ));
        }
        for (number, name) in &slides {
            if builder.is_truncated() {
                break;
            }
            let xml = zip_support::read_entry(&mut archive, name, DocumentFormat::Pptx, limits)?;
            let locator = Some(Locator::Slide {
                slide: i64::from(*number),
            });
            build_slide(&mut builder, &xml, locator, Some(*number), cancel)?;
        }
        let notes = numbered_parts(&archive, "ppt/notesSlides/notesSlide", ".xml");
        for (number, name) in &notes {
            if builder.is_truncated() {
                break;
            }
            let xml =
                zip_support::read_optional_entry(&mut archive, name, DocumentFormat::Pptx, limits)?;
            let Some(xml) = xml else {
                continue;
            };
            let locator = Some(Locator::Slide {
                slide: i64::from(*number),
            });
            build_notes(&mut builder, &xml, locator, Some(*number), cancel)?;
        }
        crate::registry::finish(builder, limits, cancel)
    }
}

/// Slide and notes parts in numeric order, not lexical order.
fn numbered_parts(
    archive: &zip::ZipArchive<std::fs::File>,
    prefix: &str,
    suffix: &str,
) -> Vec<(u32, String)> {
    let mut parts: Vec<(u32, String)> = archive
        .file_names()
        .filter_map(|name| name.ok().map(std::borrow::Cow::into_owned))
        .filter(|name| name.starts_with(prefix) && name.ends_with(suffix))
        .filter_map(|name| {
            let number = name[prefix.len()..name.len() - suffix.len()]
                .parse::<u32>()
                .ok()?;
            Some((number, name))
        })
        .collect();
    parts.sort_by_key(|(number, _)| *number);
    parts
}

/// Parse the text of one slide part.
///
/// As in DOCX, the scanner keeps white-space-only `a:t` runs (the space
/// between two differently formatted words), and a line break (`a:br`) inside
/// a paragraph separates the words around it.
fn build_slide(
    builder: &mut Builder,
    xml: &str,
    locator: Option<Locator>,
    page: Option<u32>,
    cancel: &CancelToken,
) -> Result<(), ExtractError> {
    let mut placeholder = BlockKind::SlideBody;
    let mut generated = false;
    let mut in_paragraph = false;
    let mut in_text = false;
    let mut buffer = String::new();
    for event in Events::new_preserving_whitespace(xml) {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        if builder.is_truncated() {
            break;
        }
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match local_name(name) {
                "sp" => {
                    placeholder = BlockKind::SlideBody;
                    generated = false;
                }
                "ph" => {
                    placeholder = match attribute(attrs, "type") {
                        Some("title" | "ctrTitle") => BlockKind::SlideTitle,
                        _ => BlockKind::SlideBody,
                    };
                    generated = is_generated_placeholder(attrs);
                }
                "p" => {
                    in_paragraph = true;
                    buffer.clear();
                }
                "t" => in_text = !self_closing,
                "br" if in_paragraph => buffer.push(' '),
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "t" => in_text = false,
                "p" if in_paragraph => {
                    in_paragraph = false;
                    let text = buffer.trim();
                    if !text.is_empty() && !generated {
                        builder.block(placeholder, locator, page, text)?;
                    }
                    buffer.clear();
                }
                _ => {}
            },
            Event::Text(text) => {
                if in_text {
                    buffer.push_str(text.as_ref());
                }
            }
        }
    }
    Ok(())
}

/// Whether a placeholder (`p:ph`) holds a value PowerPoint generates: the
/// slide number or the date. Its text is a field, not the author's words, so
/// indexing it only adds noise (a notes page indexed as "1").
fn is_generated_placeholder(attrs: &str) -> bool {
    matches!(attribute(attrs, "type"), Some("sldNum" | "dt"))
}

/// Parse the text of one notes part; the slide-number and date placeholders
/// are skipped as on slides.
fn build_notes(
    builder: &mut Builder,
    xml: &str,
    locator: Option<Locator>,
    page: Option<u32>,
    cancel: &CancelToken,
) -> Result<(), ExtractError> {
    let mut generated = false;
    let mut in_text = false;
    let mut buffer = String::new();
    for event in Events::new_preserving_whitespace(xml) {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        if builder.is_truncated() {
            break;
        }
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match local_name(name) {
                "sp" => generated = false,
                "ph" => generated = is_generated_placeholder(attrs),
                "t" => in_text = !self_closing,
                "p" => buffer.clear(),
                "br" => buffer.push(' '),
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "t" => in_text = false,
                "p" => {
                    let text = buffer.trim();
                    if !text.is_empty() && !generated {
                        builder.block(BlockKind::Caption, locator, page, text)?;
                    }
                    buffer.clear();
                }
                _ => {}
            },
            Event::Text(text) => {
                if in_text {
                    buffer.push_str(text.as_ref());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_styles_map_to_levels() {
        assert_eq!(heading_level("Heading1"), Some(1));
        assert_eq!(heading_level("heading 3"), Some(3));
        assert_eq!(heading_level("Subtitle"), Some(2));
        assert_eq!(heading_level("Normal"), None);
    }

    #[test]
    fn code_styles_are_recognised() {
        assert!(is_code_style("SourceCode"));
        assert!(is_code_style("VerbatimChar"));
        assert!(!is_code_style("Normal"));
    }
}
