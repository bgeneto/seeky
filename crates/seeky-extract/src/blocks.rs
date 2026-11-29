//! Raw block building: the shape every parser hands to the normalizer.
//!
//! A parser never emits the final text directly: it appends blocks to a
//! [`Builder`], which keeps the raw character offsets honest. The normalizer
//! (SPEC-0008 §5.3) is the only place that rewrites characters, and it remaps
//! these spans onto the normalized text.

use seeky_core::{BlockKind, DocumentFormat, ExtractError, Locator, TextSpan};

/// One block of the raw, un-normalized text.
#[derive(Clone, Debug)]
pub(crate) struct RawBlock {
    /// Structural kind the format reported.
    pub kind: BlockKind,
    /// Characters covered in [`RawDocument::text`].
    pub span: TextSpan,
    /// Where the block sits in its file.
    pub locator: Option<Locator>,
}

/// A parsed document before normalization.
#[derive(Clone, Debug)]
pub(crate) struct RawDocument {
    /// Format the extractor handled.
    pub format: DocumentFormat,
    /// Raw text with exactly one newline between blocks.
    pub text: String,
    /// Blocks in document order.
    pub blocks: Vec<RawBlock>,
    /// Pages or slides seen.
    pub pages: u32,
    /// Invalid byte sequences decoded lossily.
    pub lossy_replacements: u32,
    /// Bytes read from the file.
    pub bytes_read: u64,
    /// Pages that could not be read.
    pub failed_pages: Vec<u32>,
    /// MBOX records that could not be parsed.
    pub failed_messages: u32,
    /// Whether the document was images only, with no extractable text at all.
    pub image_only: bool,
}

impl RawDocument {
    /// Empty document of one format.
    pub(crate) fn new(format: DocumentFormat) -> Self {
        Self {
            format,
            text: String::new(),
            blocks: Vec::new(),
            pages: 0,
            lossy_replacements: 0,
            bytes_read: 0,
            failed_pages: Vec::new(),
            failed_messages: 0,
            image_only: false,
        }
    }
}

/// Appends blocks to a [`RawDocument`] with honest character offsets.
pub(crate) struct Builder {
    document: RawDocument,
    max_chars: u32,
    chars: u32,
    open: Option<OpenBlock>,
    empty: bool,
}

struct OpenBlock {
    kind: BlockKind,
    start: u32,
    locator: Option<Locator>,
}

impl Builder {
    /// Start a document of one format.
    pub(crate) fn new(format: DocumentFormat, max_chars: u32) -> Self {
        Self {
            document: RawDocument::new(format),
            max_chars,
            chars: 0,
            open: None,
            empty: true,
        }
    }

    /// Record bytes read from the input.
    pub(crate) fn set_bytes_read(&mut self, bytes: u64) {
        self.document.bytes_read = bytes;
    }

    /// Record invalid byte sequences decoded lossily (SPEC-0008-R7).
    pub(crate) fn add_lossy_replacements(&mut self, count: u32) {
        self.document.lossy_replacements = self.document.lossy_replacements.saturating_add(count);
    }

    /// Record that the container yielded no extractable text (SPEC-0008-R24).
    pub(crate) fn mark_image_only(&mut self) {
        self.document.image_only = true;
    }

    /// Record one failed page (SPEC-0008-R4).
    pub(crate) fn add_failed_page(&mut self, page: u32) {
        self.document.failed_pages.push(page);
    }

    /// Record one failed MBOX record (SPEC-0008-R4).
    pub(crate) fn add_failed_message(&mut self) {
        self.document.failed_messages = self.document.failed_messages.saturating_add(1);
    }

    /// Failed MBOX records so far.
    pub(crate) fn failed_messages(&self) -> u32 {
        self.document.failed_messages
    }

    /// Failed PDF pages so far.
    pub(crate) fn failed_pages(&self) -> Vec<u32> {
        self.document.failed_pages.clone()
    }

    /// Note that a page or slide exists, for the page count and boilerplate
    /// detection.
    pub(crate) fn touch_page(&mut self, page: u32) {
        self.document.pages = self.document.pages.max(page);
    }

    /// Open a block.
    pub(crate) fn begin(
        &mut self,
        kind: BlockKind,
        locator: Option<Locator>,
        page: Option<u32>,
    ) -> Result<(), ExtractError> {
        self.end()?;
        if let Some(page) = page {
            self.touch_page(page);
        }
        if !self.empty {
            self.document.text.push('\n');
            self.chars += 1;
        }
        let start = self.chars;
        self.open = Some(OpenBlock {
            kind,
            start,
            locator,
        });
        Ok(())
    }

    /// Append text to the open block, or start an anonymous paragraph block.
    pub(crate) fn write(&mut self, text: &str) -> Result<(), ExtractError> {
        if self.open.is_none() {
            self.begin(BlockKind::Paragraph, None, None)?;
        }
        let incoming = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        let observed = self.chars.saturating_add(incoming);
        if observed > self.max_chars {
            return Err(ExtractError::TooManyChars {
                limit_chars: self.max_chars,
                observed_chars: observed,
            });
        }
        self.document.text.push_str(text);
        self.chars = observed;
        Ok(())
    }

    /// Close the open block.
    ///
    /// Trailing whitespace leaves the block span (and the text); the block
    /// separator is appended after the block so the next block's start is
    /// already past it.
    pub(crate) fn end(&mut self) -> Result<(), ExtractError> {
        let Some(open) = self.open.take() else {
            return Ok(());
        };
        let mut end = self.chars;
        while end > open.start {
            match self.document.text.chars().next_back() {
                Some(character) if character.is_whitespace() => {
                    self.document.text.pop();
                    end -= 1;
                    self.chars -= 1;
                }
                _ => break,
            }
        }
        if end > open.start {
            self.document.blocks.push(RawBlock {
                kind: open.kind,
                span: TextSpan::new(open.start, end),
                locator: open.locator,
            });
            self.empty = false;
        }
        Ok(())
    }

    /// Append one whole block.
    pub(crate) fn block(
        &mut self,
        kind: BlockKind,
        locator: Option<Locator>,
        page: Option<u32>,
        text: &str,
    ) -> Result<(), ExtractError> {
        self.begin(kind, locator, page)?;
        self.write(text)?;
        self.end()
    }

    /// Finish the document.
    pub(crate) fn finish(mut self) -> Result<RawDocument, ExtractError> {
        self.end()?;
        let trimmed = self.document.text.trim_end().len();
        self.document.text.truncate(trimmed);
        Ok(self.document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0008-R1: the builder's spans are ordered, disjoint, and in bounds.
    #[test]
    fn builder_produces_ordered_disjoint_spans() {
        let mut builder = Builder::new(DocumentFormat::PlainText, 1_000);
        builder
            .block(BlockKind::Heading { level: 1 }, None, None, "One")
            .expect("heading");
        builder
            .block(BlockKind::Paragraph, None, None, "Body text  ")
            .expect("paragraph");
        let document = builder.finish().expect("document");
        assert_eq!(document.text, "One\nBody text");
        assert_eq!(document.blocks.len(), 2);
        assert_eq!(document.blocks[0].span, TextSpan::new(0, 3));
        assert_eq!(document.blocks[1].span, TextSpan::new(4, 13));
    }

    #[test]
    fn empty_blocks_are_dropped() {
        let mut builder = Builder::new(DocumentFormat::PlainText, 1_000);
        builder
            .block(BlockKind::Paragraph, None, None, "   ")
            .expect("blank");
        builder
            .block(BlockKind::Paragraph, None, None, "kept")
            .expect("kept");
        let document = builder.finish().expect("document");
        assert_eq!(document.text, "kept");
        assert_eq!(document.blocks.len(), 1);
    }
}
