//! The in-process extraction service: registry, limits, and the pipeline
//! (SPEC-0008-R1, R2, R11, R13, §5.8).

use crate::blocks::Builder;
use crate::detect;
use crate::formats::{
    CodeExtractor, DocxExtractor, EpubExtractor, HtmlExtractor, ImageExtractor, MailExtractor,
    MarkdownExtractor, OdpExtractor, OdsExtractor, OdtExtractor, PdfExtractor, PptxExtractor,
    RtfExtractor, SheetExtractor, TextExtractor,
};
use crate::language::HeuristicLanguageIdentifier;
use crate::normalize;
use crate::ocr;
use seeky_core::{
    Block, BlockKind, CancelToken, Coverage, DocumentFormat, ExtractError, ExtractInput,
    ExtractLimits, ExtractedDocument, ExtractionService, ExtractionStats, Extractor, FileClass,
    LanguageGuess, LanguageIdentifier, Locator, ParseStage, PartialReason,
};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::time::Instant;

/// The in-process extraction service (SPEC-0008 §4.2).
///
/// OCR is not wired here: the engine hands a `seeky_core::OcrTranscriber` to this
/// service in WP-3.8/SPEC-0009, and this crate never depends on `seeky-infer`.
pub struct InProcessExtraction {
    extractors: Vec<Box<dyn Extractor>>,
    language: HeuristicLanguageIdentifier,
}

impl Default for InProcessExtraction {
    fn default() -> Self {
        Self::new()
    }
}

impl InProcessExtraction {
    /// A service with every extractor and no PDFium binding.
    ///
    /// A PDF request without PDFium is `Unsupported`, never a crash: the engine
    /// does not schedule PDFs when PDFium is absent (`seeky-bench` lexical mode).
    #[must_use]
    pub fn new() -> Self {
        Self::from_extractors(Vec::new())
    }

    /// A service whose PDF extractor is bound to one PDFium library.
    #[must_use]
    pub fn with_pdfium(library: PathBuf) -> Self {
        Self::from_extractors(vec![Box::new(PdfExtractor::new(library))])
    }

    fn from_extractors(extra: Vec<Box<dyn Extractor>>) -> Self {
        let mut extractors: Vec<Box<dyn Extractor>> = vec![
            Box::new(TextExtractor {
                format: DocumentFormat::PlainText,
            }),
            Box::new(CodeExtractor),
            Box::new(MarkdownExtractor),
            Box::new(HtmlExtractor),
            Box::new(DocxExtractor),
            Box::new(OdtExtractor),
            Box::new(OdsExtractor),
            Box::new(OdpExtractor),
            Box::new(PptxExtractor),
            Box::new(SheetExtractor {
                format: DocumentFormat::Xlsx,
            }),
            Box::new(RtfExtractor),
            Box::new(EpubExtractor),
            Box::new(MailExtractor {
                format: DocumentFormat::Eml,
            }),
            Box::new(ImageExtractor::new()),
        ];
        extractors.extend(extra);
        Self {
            extractors,
            language: HeuristicLanguageIdentifier::new(),
        }
    }

    /// Override the language identifier (WP-3.9 may swap the library).
    pub fn set_language_identifier(&mut self, identifier: HeuristicLanguageIdentifier) {
        self.language = identifier;
    }

    /// The registered extractors, for the Appendix A coverage check
    /// (SPEC-0008-R2).
    #[must_use]
    pub fn coverage(&self) -> Vec<(DocumentFormat, bool)> {
        seeky_core::supported_formats()
            .into_iter()
            .map(|format| {
                let covered = self
                    .extractors
                    .iter()
                    .filter(|extractor| extractor.supports(format))
                    .count()
                    == 1;
                (format, covered)
            })
            .collect()
    }

    fn find(&self, format: DocumentFormat) -> Option<&dyn Extractor> {
        self.extractors
            .iter()
            .find(|extractor| extractor.supports(format))
            .map(AsRef::as_ref)
    }

    fn run(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let started = Instant::now();
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        if input.class == FileClass::Code && input.format != DocumentFormat::CodeText {
            return Err(ExtractError::Unsupported {
                format: input.format,
            });
        }
        let format = detect::detect(input.path, input.format)?;
        let extractor = self
            .find(format)
            .ok_or(ExtractError::Unsupported { format })?;
        let routed = ExtractInput {
            path: input.path,
            format,
            class: input.class,
        };
        let mut document = extractor.extract(&routed, limits, cancel)?;
        let elapsed = started.elapsed();
        if elapsed > limits.deadline {
            return Err(ExtractError::Timeout {
                stage: ParseStage::Parse,
            });
        }
        document.stats.duration_us = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
        Ok(document)
    }
}

impl ExtractionService for InProcessExtraction {
    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        // Panic isolation at the service boundary (SPEC-0008 §5.8).
        match std::panic::catch_unwind(AssertUnwindSafe(|| self.run(input, limits, cancel))) {
            Ok(result) => result,
            Err(_) => Err(ExtractError::PanicContained),
        }
    }
}

/// Turn a parsed document into the normalized, located, language-tagged result
/// every extractor returns.
pub(crate) fn finish(
    builder: Builder,
    limits: &ExtractLimits,
    cancel: &CancelToken,
) -> Result<ExtractedDocument, ExtractError> {
    if cancel.is_cancelled() {
        return Err(ExtractError::Cancelled);
    }
    let raw = builder.finish()?;
    let image_only = raw.image_only;
    // §5.8, R10: a cooperative deadline that stopped the pass before any text
    // produced no partial result, so the pass is a `Timeout`, which keeps the
    // previous version; `Empty` would be a verdict on a file never read.
    let no_text = if image_only {
        ExtractError::ImageOnly
    } else if raw.partial_reason == Some(PartialReason::Deadline) {
        ExtractError::Timeout {
            stage: ParseStage::Parse,
        }
    } else {
        ExtractError::Empty
    };
    if raw.text.trim().is_empty() {
        return Err(no_text);
    }
    let normalized = normalize::normalize(&raw, limits.max_chars)?;
    if normalized.text.trim().is_empty() {
        return Err(no_text);
    }
    let mut blocks = normalized.blocks;
    assign_line_locators(&mut blocks, &normalized.text, raw.line_offset);
    let language = identify(&mut blocks, &normalized.text);
    let stats = ExtractionStats {
        bytes_read: raw.bytes_read,
        chars: normalized.chars,
        blocks: u32::try_from(blocks.len()).unwrap_or(u32::MAX),
        pages: raw.pages,
        failed_pages: u32::try_from(raw.failed_pages.len()).unwrap_or(u32::MAX),
        lossy_replacements: raw.lossy_replacements,
        joins: normalized.joins,
        duration_us: 0,
    };
    let mut coverage = Coverage::complete();
    coverage.chars_indexed = u64::from(normalized.chars);
    coverage.pages_indexed = raw
        .next_page
        .map(|next| next.saturating_sub(1))
        .unwrap_or(raw.pages);
    coverage.pages_total = raw.total_pages;
    coverage.chars_total = raw.chars_total;
    coverage.next_char = raw.next_char;
    coverage.next_page = raw.next_page;
    if raw.truncated || normalized.truncated {
        coverage.complete = false;
        coverage.reason = Some(raw.partial_reason.unwrap_or(PartialReason::CharBudget));
    }
    Ok(ExtractedDocument {
        format: raw.format,
        text: normalized.text,
        blocks,
        language: Some(language),
        partial: seeky_core::PartialInfo {
            failed_pages: raw.failed_pages,
            failed_messages: raw.failed_messages,
            coverage,
        },
        ocr: None,
        stats,
    })
}

/// Fill `Line` locators from the normalized text for blocks that carry none
/// (Appendix B: line is the extracted text's own line).
fn assign_line_locators(blocks: &mut [Block], text: &str, line_offset: u32) {
    let characters: Vec<char> = text.chars().collect();
    let mut line = i64::from(line_offset).saturating_add(1);
    let mut position = 0u32;
    for block in blocks.iter_mut() {
        if block.locator.is_some() {
            continue;
        }
        let target = block.span.start;
        if target >= position {
            for character in characters
                .iter()
                .skip(usize::try_from(position).unwrap_or(0))
                .take(usize::try_from(target - position).unwrap_or(0))
            {
                if *character == '\n' {
                    line += 1;
                }
            }
            position = target;
        }
        block.locator = Some(Locator::Line { line });
    }
}

/// Per-block language, then the document vote (§5.6).
fn identify(blocks: &mut [Block], text: &str) -> LanguageGuess {
    let identifier = HeuristicLanguageIdentifier::new();
    let characters: Vec<char> = text.chars().collect();
    let mut votes: Vec<(String, f32)> = Vec::new();
    for block in blocks.iter_mut() {
        if matches!(block.kind, BlockKind::Boilerplate) || block.span.len() < 40 {
            continue;
        }
        let slice: String = characters
            .iter()
            .skip(usize::try_from(block.span.start).unwrap_or(0))
            .take(usize::try_from(block.span.len()).unwrap_or(0))
            .collect();
        let guess = identifier.identify(&slice);
        if guess.is_known() {
            votes.push((guess.tag.clone(), guess.confidence));
            block.language = Some(guess);
        }
    }
    if votes.is_empty() {
        return identifier.identify(text);
    }
    let mut totals: Vec<(String, f32)> = Vec::new();
    for (tag, confidence) in &votes {
        match totals.iter_mut().find(|(candidate, _)| candidate == tag) {
            Some((_, total)) => *total += confidence,
            None => totals.push((tag.clone(), *confidence)),
        }
    }
    totals.sort_by(|left, right| {
        right
            .1
            .partial_cmp(&left.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.0.cmp(&right.0))
    });
    let total: f32 = totals.iter().map(|(_, score)| *score).sum();
    let (tag, best) = match totals.first() {
        Some(first) => first.clone(),
        None => return LanguageGuess::unknown(),
    };
    let confidence = if total > 0.0 { best / total } else { 0.0 };
    if confidence < crate::language::CONFIDENCE_FLOOR {
        return LanguageGuess::unknown();
    }
    LanguageGuess {
        tag,
        confidence,
        unknown: false,
    }
}

/// A scanned page without an OCR pack is a permanent skip, not a failure
/// (SPEC-0008-R24).
#[must_use]
pub fn no_text_reason(image_only: bool) -> ExtractError {
    if image_only {
        ocr::no_text_error(0, &[])
    } else {
        ExtractError::Empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    fn extract_service(path: &PathBuf, format: DocumentFormat) -> ExtractedDocument {
        let service = InProcessExtraction::new();
        let limits = ExtractLimits::for_format(format);
        let input = ExtractInput {
            path,
            format,
            class: FileClass::Document,
        };
        service
            .extract(&input, &limits, &CancelToken::new())
            .expect("extracted")
    }

    // SPEC-0008-R2: every format of Appendix A has exactly one extractor.
    #[test]
    fn every_supported_format_has_an_extractor() {
        let service = InProcessExtraction::with_pdfium(PathBuf::from("pdfium"));
        for (format, covered) in service.coverage() {
            assert!(covered, "no extractor for {format:?}");
        }
    }

    // SPEC-0008 §5.8, R10: a cooperative deadline that stops a pass before it
    // reads any text is a `Timeout` (the previous version stays), never an
    // `Empty` verdict on a file that was not read.
    #[test]
    fn deadline_before_any_text_is_a_timeout_not_empty() {
        let service = InProcessExtraction::new();
        let path = fixture("renewal.txt");
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::PlainText,
            class: FileClass::Document,
        };
        let limits = ExtractLimits {
            deadline: std::time::Duration::ZERO,
            ..ExtractLimits::for_format(DocumentFormat::PlainText)
        };
        assert_eq!(
            service
                .extract(&input, &limits, &CancelToken::new())
                .expect_err("the deadline passed before any text"),
            ExtractError::Timeout {
                stage: ParseStage::Parse
            }
        );
    }

    // SPEC-0008-R1: extracted blocks are ordered, disjoint, and in bounds.
    #[test]
    fn blocks_have_ordered_disjoint_spans() {
        let document = extract_service(&fixture("renewal.txt"), DocumentFormat::PlainText);
        let total = document.char_len();
        let mut previous = 0u32;
        for block in &document.blocks {
            assert!(block.span.is_within(total), "span out of bounds");
            assert!(block.span.start >= previous, "spans overlap");
            assert!(!block.span.is_empty(), "empty block");
            previous = block.span.end;
        }
    }

    // SPEC-0008-R9: statistics are counts and sizes only.
    #[test]
    fn extraction_stats_are_counts_and_sizes_only() {
        let document = extract_service(&fixture("renewal.txt"), DocumentFormat::PlainText);
        assert!(document.stats.bytes_read > 0);
        assert!(document.stats.chars > 0);
        assert_eq!(
            document.stats.blocks,
            u32::try_from(document.blocks.len()).unwrap_or(0)
        );
        assert_eq!(
            document.stats.chars,
            u32::try_from(document.text.chars().count()).unwrap_or(0)
        );
    }

    // SPEC-0008-R15: the document and long blocks carry a language.
    #[test]
    fn file_and_block_languages_are_recorded() {
        let portuguese = extract_service(&fixture("contrato.txt"), DocumentFormat::PlainText);
        let guess = portuguese.language.clone().expect("document language");
        assert_eq!(guess.tag, "pt", "guess={guess:?}");
        assert!(
            portuguese
                .blocks
                .iter()
                .any(|block| block.language.is_some())
        );
        let english = extract_service(&fixture("renewal.txt"), DocumentFormat::PlainText);
        let guess = english.language.clone().expect("document language");
        assert_eq!(guess.tag, "en", "guess={guess:?}");
    }

    // SPEC-0008-R8: an empty file is Empty, not a panic.
    #[test]
    fn empty_file_is_recorded_once() {
        let service = InProcessExtraction::new();
        let limits = ExtractLimits::for_format(DocumentFormat::PlainText);
        let path = fixture("empty.txt");
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::PlainText,
            class: FileClass::Document,
        };
        let error = service
            .extract(&input, &limits, &CancelToken::new())
            .expect_err("empty");
        assert_eq!(error, ExtractError::Empty);
    }

    // SPEC-0008-R10 (containment part): a panic never escapes the service.
    #[test]
    fn extractor_panic_is_contained_and_typed() {
        struct Panicking;
        impl Extractor for Panicking {
            fn format(&self) -> DocumentFormat {
                DocumentFormat::PlainText
            }
            fn extract(
                &self,
                _input: &ExtractInput<'_>,
                _limits: &ExtractLimits,
                _cancel: &CancelToken,
            ) -> Result<ExtractedDocument, ExtractError> {
                panic!("a hostile parser panicked");
            }
        }
        let service = InProcessExtraction {
            extractors: vec![Box::new(Panicking)],
            language: HeuristicLanguageIdentifier::new(),
        };
        let path = fixture("renewal.txt");
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::PlainText,
            class: FileClass::Document,
        };
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            service.extract(&input, &ExtractLimits::default(), &CancelToken::new())
        }));
        // The service catches the panic itself, so the outer catch never fires.
        match result {
            Ok(inner) => assert_eq!(
                inner.expect_err("panic contained"),
                ExtractError::PanicContained
            ),
            Err(_) => panic!("the panic escaped the service boundary"),
        }
    }

    // SPEC-0008-R13: a failed extraction returns a value and writes nothing.
    #[test]
    fn failed_extraction_leaves_no_partial_document() {
        let service = InProcessExtraction::new();
        let limits = ExtractLimits {
            max_input_bytes: 1,
            ..ExtractLimits::for_format(DocumentFormat::PlainText)
        };
        let path = fixture("renewal.txt");
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::PlainText,
            class: FileClass::Document,
        };
        assert!(matches!(
            service.extract(&input, &limits, &CancelToken::new()),
            Err(ExtractError::TooLarge { .. })
        ));
        // Nothing was written beside the fixture.
        let entries = std::fs::read_dir(path.parent().expect("parent")).expect("dir");
        for entry in entries.flatten() {
            let name = entry.file_name();
            assert!(
                !name.to_string_lossy().starts_with("renewal.txt."),
                "extraction created {name:?}"
            );
        }
    }

    // SPEC-0008-R6: code files are a separate class and only exist in the
    // registry as code.
    #[test]
    fn code_class_is_never_routed_to_a_document_extractor() {
        let service = InProcessExtraction::new();
        let path = fixture("renewal.txt");
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::PlainText,
            class: FileClass::Code,
        };
        assert_eq!(
            service
                .extract(&input, &ExtractLimits::default(), &CancelToken::new())
                .expect_err("code class"),
            ExtractError::Unsupported {
                format: DocumentFormat::PlainText
            }
        );
    }
}
