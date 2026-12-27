//! Document extraction, normalization, language identification, and chunking
//! contracts (SPEC-0008).
//!
//! This module holds types and traits only (`serde` + `thiserror`, SPEC-0001
//! R14): parsers, the normalizer, the language identifier, and the chunker
//! live in `seeky-extract`, and the pipeline wiring in `seeky-engine`.

use crate::storage::Locator;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

/// Half-open range of characters into [`ExtractedDocument::text`], never bytes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct TextSpan {
    /// First character index.
    pub start: u32,
    /// One past the last character index.
    pub end: u32,
}

impl TextSpan {
    /// Build a span.
    #[must_use]
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    /// Number of characters covered.
    #[must_use]
    pub const fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    /// Whether the span covers nothing.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }

    /// Whether the span lies inside `limit` characters.
    #[must_use]
    pub const fn is_within(self, limit: u32) -> bool {
        self.start <= self.end && self.end <= limit
    }
}

/// Structural kind of one block of extracted text (SPEC-0008 Appendix B).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum BlockKind {
    /// Document or page title.
    Title,
    /// Section heading with a one-based level.
    Heading {
        /// One-based heading level; nests the heading path.
        level: u8,
    },
    /// Body paragraph.
    Paragraph,
    /// One item of a list.
    ListItem,
    /// One cell of a table.
    TableCell,
    /// Source or fenced code.
    Code,
    /// Title placeholder of a slide.
    SlideTitle,
    /// Body placeholder of a slide.
    SlideBody,
    /// A row of a spreadsheet.
    SheetRow,
    /// One or more header fields of a message.
    MessageHeader,
    /// Figure, table, or speaker-note caption.
    Caption,
    /// Repeated page header or footer.
    Boilerplate,
    /// Text whose structure the extractor could not classify.
    Other,
}

impl BlockKind {
    /// Heading level for a heading kind.
    #[must_use]
    pub const fn heading_level(self) -> Option<u8> {
        match self {
            Self::Heading { level } => Some(level),
            _ => None,
        }
    }

    /// Whether this kind opens a heading path level.
    #[must_use]
    pub const fn is_heading(self) -> bool {
        matches!(self, Self::Heading { .. } | Self::SlideTitle)
    }
}

/// One ordered block of [`ExtractedDocument::text`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    /// Structural kind.
    pub kind: BlockKind,
    /// Characters covered, in [`ExtractedDocument::text`].
    pub span: TextSpan,
    /// Where the block sits in its file, when the format has a locator.
    pub locator: Option<Locator>,
    /// Per-block language guess for sufficiently long blocks (SPEC-0008-R15).
    ///
    /// Extraction-time metadata only: it feeds the document vote and
    /// evaluation tooling, and is never persisted per passage.
    pub language: Option<LanguageGuess>,
}

/// A supported file format (SPEC-0008 Appendix A).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentFormat {
    /// `.txt`, `.text`, `.log`.
    PlainText,
    /// `.md`, `.markdown`.
    Markdown,
    /// `.html`, `.htm`.
    Html,
    /// `.pdf`.
    Pdf,
    /// `.docx`.
    Docx,
    /// `.xlsx`.
    Xlsx,
    /// `.xls` (legacy binary).
    Xls,
    /// `.pptx`.
    Pptx,
    /// `.odt`.
    Odt,
    /// `.ods` (OpenDocument Spreadsheet).
    Ods,
    /// `.odp` (OpenDocument Presentation).
    Odp,
    /// `.rtf`.
    Rtf,
    /// `.epub`.
    Epub,
    /// `.eml`.
    Eml,
    /// `.mbox`.
    Mbox,
    /// `.csv`.
    Csv,
    /// `.json`.
    Json,
    /// `.jsonl`.
    Jsonl,
    /// `.xml`.
    Xml,
    /// `.yaml`, `.yml`.
    Yaml,
    /// `.toml`.
    Toml,
    /// `.rst`.
    Rst,
    /// `.log`.
    Log,
    /// A source file from the ADR-0024 list.
    CodeText,
    /// A standalone raster image from the ADR-0078 list.
    Image,
}

impl DocumentFormat {
    /// Every format, in declaration order (ADR-0091: the recipe table and the
    /// store's stamps are keyed by [`Self::label`]).
    pub const ALL: [Self; 25] = [
        Self::PlainText,
        Self::Markdown,
        Self::Html,
        Self::Pdf,
        Self::Docx,
        Self::Xlsx,
        Self::Xls,
        Self::Pptx,
        Self::Odt,
        Self::Ods,
        Self::Odp,
        Self::Rtf,
        Self::Epub,
        Self::Eml,
        Self::Mbox,
        Self::Csv,
        Self::Json,
        Self::Jsonl,
        Self::Xml,
        Self::Yaml,
        Self::Toml,
        Self::Rst,
        Self::Log,
        Self::CodeText,
        Self::Image,
    ];

    /// The format whose [`Self::label`] is `label`, the inverse of `label`
    /// (ADR-0091: a stored recipe stamp names its format by label).
    #[must_use]
    pub fn parse(label: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|format| format.label() == label)
    }

    /// Short lowercase label for logs and statistics (never a path).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::PlainText => "plain-text",
            Self::Markdown => "markdown",
            Self::Html => "html",
            Self::Pdf => "pdf",
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Xls => "xls",
            Self::Pptx => "pptx",
            Self::Odt => "odt",
            Self::Ods => "ods",
            Self::Odp => "odp",
            Self::Rtf => "rtf",
            Self::Epub => "epub",
            Self::Eml => "eml",
            Self::Mbox => "mbox",
            Self::Csv => "csv",
            Self::Json => "json",
            Self::Jsonl => "jsonl",
            Self::Xml => "xml",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::Rst => "rst",
            Self::Log => "log",
            Self::CodeText => "code",
            Self::Image => "image",
        }
    }

    /// Whether the format is a ZIP-based container that must fail atomically
    /// (SPEC-0008-R4).
    #[must_use]
    pub const fn is_archive_container(self) -> bool {
        matches!(
            self,
            Self::Docx | Self::Xlsx | Self::Pptx | Self::Odt | Self::Ods | Self::Odp | Self::Epub
        )
    }

    /// Whether the format is paginated, so repeated headers and footers can be
    /// marked as boilerplate (SPEC-0008 §5.3 step 5).
    #[must_use]
    pub const fn is_paginated(self) -> bool {
        matches!(self, Self::Pdf)
    }
}

/// Whether a file is indexed by default or only with an opt-in setting.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileClass {
    /// Indexed by default.
    Document,
    /// Indexed only while `index.code_indexing` is on (ADR-0024).
    Code,
    /// Indexed only while `index.image_ocr` is on (ADR-0078).
    Image,
}

/// One extension of the authoritative Appendix A table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExtensionEntry {
    /// Lowercase extension without a dot.
    pub extension: &'static str,
    /// Format the extension maps to.
    pub format: DocumentFormat,
    /// Class the extension belongs to.
    pub class: FileClass,
}

/// Appendix A of SPEC-0008: the only class and extension list in the
/// workspace. Adding an entry is a spec change.
pub const SUPPORTED_EXTENSIONS: &[ExtensionEntry] = &[
    ExtensionEntry {
        extension: "txt",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "text",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "log",
        format: DocumentFormat::Log,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "md",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "markdown",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "rst",
        format: DocumentFormat::Rst,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "html",
        format: DocumentFormat::Html,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "htm",
        format: DocumentFormat::Html,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "pdf",
        format: DocumentFormat::Pdf,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "docx",
        format: DocumentFormat::Docx,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "xlsx",
        format: DocumentFormat::Xlsx,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "xls",
        format: DocumentFormat::Xls,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "pptx",
        format: DocumentFormat::Pptx,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "odt",
        format: DocumentFormat::Odt,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "ods",
        format: DocumentFormat::Ods,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "odp",
        format: DocumentFormat::Odp,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "rtf",
        format: DocumentFormat::Rtf,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "epub",
        format: DocumentFormat::Epub,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "eml",
        format: DocumentFormat::Eml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mbox",
        format: DocumentFormat::Mbox,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "csv",
        format: DocumentFormat::Csv,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "json",
        format: DocumentFormat::Json,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "jsonl",
        format: DocumentFormat::Jsonl,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "xml",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "yaml",
        format: DocumentFormat::Yaml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "yml",
        format: DocumentFormat::Yaml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "toml",
        format: DocumentFormat::Toml,
        class: FileClass::Document,
    },
    // Appendix A v0.6: light-markup and text-data variants (D-0140).
    ExtensionEntry {
        extension: "adoc",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "asciidoc",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "typ",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "tex",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "latex",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "ltx",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "bib",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "texi",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "texinfo",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "org",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "textile",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "wiki",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mediawiki",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "creole",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "pod",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "rdoc",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "t2t",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "fountain",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "nfo",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "srt",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "vtt",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "sbv",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "ass",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "ssa",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "tsv",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "ics",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "vcf",
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mkd",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mkdn",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mdown",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mdwn",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mkdown",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "markdn",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mdtxt",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mdtext",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mdx",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "rmd",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "qmd",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "livemd",
        format: DocumentFormat::Markdown,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "rest",
        format: DocumentFormat::Rst,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "xhtml",
        format: DocumentFormat::Html,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "xhtm",
        format: DocumentFormat::Html,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "xht",
        format: DocumentFormat::Html,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "shtml",
        format: DocumentFormat::Html,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "shtm",
        format: DocumentFormat::Html,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mhtml",
        format: DocumentFormat::Html,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "mhtm",
        format: DocumentFormat::Html,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "rss",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "atom",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "opml",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "xlf",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "xliff",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "dita",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "ditamap",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "dbk",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "fb2",
        format: DocumentFormat::Xml,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "geojson",
        format: DocumentFormat::Json,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "json5",
        format: DocumentFormat::Json,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "jsonc",
        format: DocumentFormat::Json,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "jsonld",
        format: DocumentFormat::Json,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "ndjson",
        format: DocumentFormat::Jsonl,
        class: FileClass::Document,
    },
    ExtensionEntry {
        extension: "c",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "h",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cpp",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "hpp",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cc",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cxx",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cs",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "java",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "kt",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "go",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "rs",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "py",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "pyw",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "js",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "jsx",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "mjs",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cjs",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "ts",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "tsx",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "rb",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "php",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "pl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "lua",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "r",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "jl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "swift",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "scala",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "dart",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "sh",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "bash",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "zsh",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "ps1",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "psm1",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "bat",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cmd",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "vbs",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "sql",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "f",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "for",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "f77",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "f90",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "f95",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "f03",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "asm",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    // Appendix A v0.16 (ADR-0075): expanded opt-in code extensions across the
    // five lightweight lexical families.
    ExtensionEntry {
        extension: "hh",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "hxx",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "m",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "mm",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cu",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cuh",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "zig",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "groovy",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "proto",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "v",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "sv",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "glsl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "hlsl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "wgsl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "fish",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "ksh",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "awk",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "psd1",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "ex",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "exs",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "nim",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cr",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cmake",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "mk",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "tf",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "hcl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "nix",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "graphql",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "gql",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "tcl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "f08",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "f18",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "hs",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "ada",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "adb",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "ads",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "vhdl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "elm",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "pas",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "dpr",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "s",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "erl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "hrl",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "clj",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cljs",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "cljc",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "lisp",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "scm",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "el",
        format: DocumentFormat::CodeText,
        class: FileClass::Code,
    },
    ExtensionEntry {
        extension: "png",
        format: DocumentFormat::Image,
        class: FileClass::Image,
    },
    ExtensionEntry {
        extension: "jpg",
        format: DocumentFormat::Image,
        class: FileClass::Image,
    },
    ExtensionEntry {
        extension: "jpeg",
        format: DocumentFormat::Image,
        class: FileClass::Image,
    },
    ExtensionEntry {
        extension: "webp",
        format: DocumentFormat::Image,
        class: FileClass::Image,
    },
    ExtensionEntry {
        extension: "tif",
        format: DocumentFormat::Image,
        class: FileClass::Image,
    },
    ExtensionEntry {
        extension: "tiff",
        format: DocumentFormat::Image,
        class: FileClass::Image,
    },
    ExtensionEntry {
        extension: "bmp",
        format: DocumentFormat::Image,
        class: FileClass::Image,
    },
];

/// The data files of Appendix A (SPEC-0008-R39, ADR-0116): they are found by
/// their words, so they get no vector. The only list; every layer asks
/// [`is_data_extension`].
pub const DATA_EXTENSIONS: &[&str] = &[
    "json", "jsonl", "xml", "yaml", "yml", "toml", "csv", "tsv", "log",
];

/// Whether a file extension (without a dot, any case) is one of a data file.
#[must_use]
pub fn is_data_extension(extension: &str) -> bool {
    DATA_EXTENSIONS
        .iter()
        .any(|data| extension.eq_ignore_ascii_case(data))
}

/// Classify a file extension (without a dot, any case) with Appendix A.
///
/// `None` means the extension is outside the supported table, so the file is
/// never enqueued (SPEC-0007-R40) and never handed to a parser.
#[must_use]
pub fn classify_extension(extension: &str) -> Option<(DocumentFormat, FileClass)> {
    let lowered = extension.trim_start_matches('.').to_ascii_lowercase();
    SUPPORTED_EXTENSIONS
        .iter()
        .find(|entry| entry.extension == lowered)
        .map(|entry| (entry.format, entry.class))
}

/// Every distinct format of Appendix A, in table order.
#[must_use]
pub fn supported_formats() -> Vec<DocumentFormat> {
    let mut formats: Vec<DocumentFormat> = Vec::new();
    for entry in SUPPORTED_EXTENSIONS {
        if !formats.contains(&entry.format) {
            formats.push(entry.format);
        }
    }
    formats
}

/// A primary-language guess (SPEC-0008-R14).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LanguageGuess {
    /// BCP-47 primary language subtag, for example `pt` or `en`.
    pub tag: String,
    /// Confidence in `0.0..=1.0`.
    pub confidence: f32,
    /// Whether the evidence was too weak to name a language.
    pub unknown: bool,
}

impl LanguageGuess {
    /// The documented "no evidence" guess.
    #[must_use]
    pub fn unknown() -> Self {
        Self {
            tag: "und".to_string(),
            confidence: 0.0,
            unknown: true,
        }
    }

    /// Whether the guess names a language.
    #[must_use]
    pub fn is_known(&self) -> bool {
        !self.unknown && !self.tag.is_empty() && self.tag != "und"
    }
}

/// Native, non-neural language identification (SPEC-0008-R14).
pub trait LanguageIdentifier: Send + Sync {
    /// Identify the primary language of `text`.
    fn identify(&self, text: &str) -> LanguageGuess;
}

/// One page of an OCR provenance record (SPEC-0008-R23).
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct OcrPageRecord {
    /// One-based page number.
    pub page: u32,
    /// Mean per-token confidence when the engine reports one.
    pub mean_confidence: Option<f32>,
}

/// Which OCR engine produced a file's text (SPEC-0008-R23).
///
/// WP-3.8 persists it per file (SPEC-0009's schema addition); this spec owns
/// its content and the comparison rule that decides a re-OCR.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OcrProvenance {
    /// Engine identifier, for example a manifest model id.
    pub engine_id: String,
    /// Engine revision.
    pub engine_revision: String,
    /// Preprocessing version the engine ran with.
    pub preprocessing_version: u32,
    /// Per-page records, so a changed page is identifiable.
    pub pages: Vec<OcrPageRecord>,
}

impl OcrProvenance {
    /// Whether a file with this record must be re-transcribed by `active`.
    ///
    /// A difference in engine id, engine revision, or preprocessing version
    /// requires a re-OCR (SPEC-0008-R23).
    #[must_use]
    pub fn requires_reocr(&self, active: &Self) -> bool {
        self.engine_id != active.engine_id
            || self.engine_revision != active.engine_revision
            || self.preprocessing_version != active.preprocessing_version
    }
}

/// Why an extraction stopped before the end of its source (ADR-0058).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartialReason {
    /// The per-pass character budget was reached.
    CharBudget,
    /// The per-pass page budget was reached.
    PageBudget,
    /// The pass deadline was reached.
    Deadline,
    /// The extraction memory budget was reached.
    MemoryBudget,
    /// The semantic lane embedded its per-pass passage budget.
    SemanticBudget,
    /// The OCR pass transcribed its page budget.
    OcrPageBudget,
    /// The file was a typed permanent skip; only its filename entry exists.
    HardSkip,
}

impl PartialReason {
    /// Stable label for health and events; never parsed by a UI.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CharBudget => "char_budget",
            Self::PageBudget => "page_budget",
            Self::Deadline => "deadline",
            Self::MemoryBudget => "memory_budget",
            Self::SemanticBudget => "semantic_budget",
            Self::OcrPageBudget => "ocr_page_budget",
            Self::HardSkip => "hard_skip",
        }
    }

    /// Parse a persisted label.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "char_budget" => Some(Self::CharBudget),
            "page_budget" => Some(Self::PageBudget),
            "deadline" => Some(Self::Deadline),
            "memory_budget" => Some(Self::MemoryBudget),
            "semantic_budget" => Some(Self::SemanticBudget),
            "ocr_page_budget" => Some(Self::OcrPageBudget),
            "hard_skip" => Some(Self::HardSkip),
            _ => None,
        }
    }
}

/// How much of one source an extraction or embedding pass covered (ADR-0058).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Coverage {
    /// Whether the whole source and every vector is committed.
    pub complete: bool,
    /// Normalized characters indexed so far.
    pub chars_indexed: u64,
    /// Total normalized characters, when the source can know it cheaply.
    pub chars_total: Option<u64>,
    /// Pages committed so far.
    pub pages_indexed: u32,
    /// Total pages, when the format can know it without reading everything.
    pub pages_total: Option<u32>,
    /// Why the pass stopped, when it did.
    pub reason: Option<PartialReason>,
    /// Next text offset to extract, when a later text pass is needed.
    pub next_char: Option<u64>,
    /// Next one-based page to extract, when a later page pass is needed.
    pub next_page: Option<u32>,
}

impl Default for Coverage {
    fn default() -> Self {
        Self::complete()
    }
}

impl Coverage {
    /// A complete coverage record.
    #[must_use]
    pub const fn complete() -> Self {
        Self {
            complete: true,
            chars_indexed: 0,
            chars_total: None,
            pages_indexed: 0,
            pages_total: None,
            reason: None,
            next_char: None,
            next_page: None,
        }
    }

    /// A partial coverage record with its reason.
    #[must_use]
    pub fn partial(reason: PartialReason) -> Self {
        Self {
            complete: false,
            chars_indexed: 0,
            chars_total: None,
            pages_indexed: 0,
            pages_total: None,
            reason: Some(reason),
            next_char: None,
            next_page: None,
        }
    }
}

/// Counters for a partial extraction (SPEC-0008-R4, ADR-0058).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct PartialInfo {
    /// One-based pages that could not be read, ascending.
    pub failed_pages: Vec<u32>,
    /// MBOX records that could not be parsed.
    pub failed_messages: u32,
    /// Coverage of the source; complete unless a soft budget stopped it.
    #[serde(default)]
    pub coverage: Coverage,
}

impl PartialInfo {
    /// Whether the extraction was complete.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.failed_pages.is_empty() && self.failed_messages == 0 && self.coverage.complete
    }
}

/// Per-file extraction statistics; counts and sizes only (SPEC-0008-R9).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ExtractionStats {
    /// Bytes read from the file.
    pub bytes_read: u64,
    /// Characters in the normalized text.
    pub chars: u32,
    /// Blocks produced.
    pub blocks: u32,
    /// Pages seen.
    pub pages: u32,
    /// Pages that could not be read.
    pub failed_pages: u32,
    /// Invalid sequences decoded lossily (SPEC-0008-R7).
    pub lossy_replacements: u32,
    /// Hyphen joins and NFC rewrites recorded in the offset map.
    pub joins: u32,
    /// Wall-clock duration of the extraction in microseconds.
    pub duration_us: u64,
}

/// The normalized extraction result of one file (SPEC-0008 §4.1).
#[derive(Clone, Debug)]
pub struct ExtractedDocument {
    /// Detected format.
    pub format: DocumentFormat,
    /// Normalized text; every block and chunk span indexes it in characters.
    pub text: String,
    /// Ordered, non-overlapping blocks.
    pub blocks: Vec<Block>,
    /// Document language guess.
    pub language: Option<LanguageGuess>,
    /// Partial-extraction record.
    pub partial: PartialInfo,
    /// OCR provenance when a transcriber produced text.
    pub ocr: Option<OcrProvenance>,
    /// Per-file statistics.
    pub stats: ExtractionStats,
}

impl ExtractedDocument {
    /// Build an empty document of one format.
    #[must_use]
    pub fn empty(format: DocumentFormat) -> Self {
        Self {
            format,
            text: String::new(),
            blocks: Vec::new(),
            language: None,
            partial: PartialInfo::default(),
            ocr: None,
            stats: ExtractionStats::default(),
        }
    }

    /// Character length of the normalized text.
    #[must_use]
    pub fn char_len(&self) -> u32 {
        u32::try_from(self.text.chars().count()).unwrap_or(u32::MAX)
    }
}

/// One extraction request (SPEC-0008 §4.2).
#[derive(Clone, Copy, Debug)]
pub struct ExtractInput<'a> {
    /// Read-only file path; never logged and never stored by extraction.
    pub path: &'a Path,
    /// Format the caller routed the file to.
    pub format: DocumentFormat,
    /// Class the caller resolved from Appendix A.
    pub class: FileClass,
}

/// Per-extraction limits (SPEC-0008 §4.2, §4.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtractLimits {
    /// Wall-clock budget for one pass.
    pub deadline: Duration,
    /// Input-size cap, checked before reading past it.
    pub max_input_bytes: u64,
    /// Character cap of one pass's normalized text (ADR-0058).
    pub max_chars: u32,
    /// First character of this pass (0 starts at the beginning).
    pub start_char: u64,
    /// First one-based page of this pass (0 starts at page 1).
    pub start_page: u32,
    /// Page cap of one pass (ADR-0058).
    pub max_pages_per_pass: u32,
    /// Per-extraction allocation cap.
    pub max_memory_bytes: u64,
    /// PDF partial tolerance: above this ratio the file is `Malformed`.
    pub max_failed_page_ratio: f32,
    /// MBOX message tolerance: above this count the file is `Malformed`.
    pub max_failed_records: u32,
}

impl ExtractLimits {
    /// The §4.5 defaults for one format.
    #[must_use]
    pub fn for_format(format: DocumentFormat) -> Self {
        let max_input_bytes = match format {
            // ADR-0058: a real 259.1 MiB text-layer PDF was only 3.1 MiB over
            // the old 256 MiB cap; 512 MiB is provisional until the
            // large-document report.
            DocumentFormat::Pdf => 536_870_912,
            DocumentFormat::Docx
            | DocumentFormat::Xlsx
            | DocumentFormat::Xls
            | DocumentFormat::Pptx
            | DocumentFormat::Odt
            | DocumentFormat::Ods
            | DocumentFormat::Odp => 134_217_728,
            DocumentFormat::Epub => 134_217_728,
            DocumentFormat::Eml | DocumentFormat::Mbox => 268_435_456,
            DocumentFormat::Image => ImageOcrFilterConfig::DEFAULT_MAX_BYTES,
            _ => 33_554_432,
        };
        // PDFium keeps page resources alive while a document is open; the
        // measured 259 MiB / 1,305-page probe peaked at 557 MiB without the
        // full-file buffer, so the generic 512 MiB cap is too tight for PDF.
        let max_memory_bytes = match format {
            DocumentFormat::Pdf => 1_073_741_824,
            _ => 536_870_912,
        };
        Self {
            deadline: Duration::from_millis(20_000),
            max_input_bytes,
            // ADR-0058: one pass of normalized text. A longer document is
            // partial and continues from `Coverage::next_char`/`next_page`.
            max_chars: 5_000_000,
            start_char: 0,
            start_page: 0,
            max_pages_per_pass: 2_000,
            max_memory_bytes,
            max_failed_page_ratio: 0.2,
            max_failed_records: 256,
        }
    }
}

impl Default for ExtractLimits {
    fn default() -> Self {
        Self::for_format(DocumentFormat::PlainText)
    }
}

/// Pre-OCR and post-OCR filter thresholds for standalone image files (ADR-0078).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageOcrFilterConfig {
    /// `ocr.image.min_bytes`: skip encoded files smaller than this before OCR.
    pub min_bytes: u64,
    /// `ocr.image.max_bytes`: refuse encoded files larger than this.
    pub max_bytes: u64,
    /// `ocr.image.min_side_px`: skip images whose width or height is smaller.
    pub min_side_px: u32,
    /// `ocr.image.max_decoded_pixels`: refuse images with more pixels. A
    /// smaller picture that is above `ocr.max_pixels_per_page` is reduced
    /// before recognition (ADR-0107).
    pub max_decoded_pixels: u32,
    /// `ocr.image.min_alnum_chars`: minimum Unicode alphanumeric characters.
    pub min_alnum_chars: u32,
    /// `ocr.image.min_words`: minimum words with ≥ 2 alphanumeric chars (`3` = `> 2`).
    pub min_words: u32,
    /// Minimum alphanumeric fraction among non-whitespace characters.
    pub min_alnum_ratio: f32,
    /// `ocr.image.min_confidence`: minimum mean OCR confidence when reported.
    pub min_confidence: f32,
}

impl ImageOcrFilterConfig {
    /// Provisional minimum encoded size (4 KiB) to skip icons/favicons.
    pub const DEFAULT_MIN_BYTES: u64 = 4_096;
    /// Provisional maximum encoded size (64 MiB), aligned with `ImageDecodeCaps`.
    pub const DEFAULT_MAX_BYTES: u64 = 67_108_864;
    /// Provisional minimum width/height in pixels.
    pub const DEFAULT_MIN_SIDE_PX: u32 = 128;
    /// Provisional maximum of a picture that is decoded at all.
    pub const DEFAULT_MAX_DECODED_PIXELS: u32 = 40_000_000;
    /// Provisional minimum Unicode alphanumeric characters (ADR-0078 D2).
    pub const DEFAULT_MIN_ALNUM_CHARS: u32 = 12;
    /// Provisional minimum words with ≥ 2 alnum chars (`> 2` words, ADR-0078 D2).
    pub const DEFAULT_MIN_WORDS: u32 = 3;
    /// Provisional minimum alphanumeric ratio among non-whitespace chars.
    pub const DEFAULT_MIN_ALNUM_RATIO: f32 = 0.5;
    /// Provisional minimum mean OCR confidence when reported.
    pub const DEFAULT_MIN_CONFIDENCE: f32 = 0.45;
}

impl Default for ImageOcrFilterConfig {
    fn default() -> Self {
        Self {
            min_bytes: Self::DEFAULT_MIN_BYTES,
            max_bytes: Self::DEFAULT_MAX_BYTES,
            min_side_px: Self::DEFAULT_MIN_SIDE_PX,
            max_decoded_pixels: Self::DEFAULT_MAX_DECODED_PIXELS,
            min_alnum_chars: Self::DEFAULT_MIN_ALNUM_CHARS,
            min_words: Self::DEFAULT_MIN_WORDS,
            min_alnum_ratio: Self::DEFAULT_MIN_ALNUM_RATIO,
            min_confidence: Self::DEFAULT_MIN_CONFIDENCE,
        }
    }
}

/// Which stage of an extraction failed (SPEC-0008 §4.2).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParseStage {
    /// Opening the container or file.
    Open,
    /// Decoding bytes to Unicode.
    Decode,
    /// Reading the format's structure.
    Parse,
    /// Normalizing the text.
    Normalize,
    /// Chunking the document.
    Chunk,
}

impl ParseStage {
    /// Short label for logs.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Decode => "decode",
            Self::Parse => "parse",
            Self::Normalize => "normalize",
            Self::Chunk => "chunk",
        }
    }
}

/// Typed extraction outcome; it never carries document text or a path
/// (SPEC-0008-R9).
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ExtractError {
    /// No extractor handles the format.
    #[error("unsupported format: {}", .format.label())]
    Unsupported {
        /// Format that was requested.
        format: DocumentFormat,
    },
    /// The container is malformed, truncated, or contradicts its extension.
    #[error("malformed {} during {}", .format.label(), .stage.label())]
    Malformed {
        /// Format that was requested.
        format: DocumentFormat,
        /// Stage that failed.
        stage: ParseStage,
    },
    /// The file is encrypted and no password flow exists in 1.0.
    #[error("encrypted {}", .format.label())]
    Encrypted {
        /// Format that was requested.
        format: DocumentFormat,
    },
    /// The input exceeded its size cap.
    #[error("input exceeds {limit_bytes} bytes")]
    TooLarge {
        /// Cap that was exceeded.
        limit_bytes: u64,
    },
    /// The normalized text exceeded the character cap.
    #[error("text exceeds {limit_chars} characters (observed {observed_chars})")]
    TooManyChars {
        /// Cap that was exceeded.
        limit_chars: u32,
        /// Characters observed before the cap was reported.
        observed_chars: u32,
    },
    /// Binary content failed the binary test.
    #[error("binary content")]
    Binary,
    /// The file has no extractable text.
    #[error("no extractable text")]
    Empty,
    /// The file is images only and no OCR pack is installed.
    #[error("image-only content")]
    ImageOnly,
    /// The per-file deadline expired.
    #[error("deadline expired during {}", .stage.label())]
    Timeout {
        /// Stage that was running.
        stage: ParseStage,
    },
    /// The per-extraction memory cap was reached.
    #[error("memory cap of {limit_bytes} bytes reached")]
    MemoryLimit {
        /// Cap that was reached.
        limit_bytes: u64,
    },
    /// A panic was caught at the service boundary.
    #[error("panic contained")]
    PanicContained,
    /// The caller cancelled the extraction.
    #[error("cancelled")]
    Cancelled,
    /// A scanned page was found and no OCR transcriber is wired.
    #[error("OCR unavailable")]
    OcrUnavailable,
    /// A worker transport exited.
    #[error("worker exited with code {code}")]
    WorkerExited {
        /// Exit code of the worker.
        code: i32,
    },
    /// The operating system refused an I/O request.
    #[error("I/O error: {kind:?}")]
    Io {
        /// Error kind, without the path or message that could leak content.
        kind: std::io::ErrorKind,
    },
}

/// One format extractor (SPEC-0008 §4.2).
pub trait Extractor: Send + Sync {
    /// Primary format this extractor serves.
    fn format(&self) -> DocumentFormat;

    /// Whether this extractor handles `format`.
    fn supports(&self, format: DocumentFormat) -> bool {
        self.format() == format
    }

    /// Extract one file.
    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &crate::CancelToken,
    ) -> Result<ExtractedDocument, ExtractError>;
}

/// The engine's only extraction entry point (SPEC-0008-R11).
pub trait ExtractionService: Send + Sync {
    /// Extract one file.
    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &crate::CancelToken,
    ) -> Result<ExtractedDocument, ExtractError>;

    /// The extraction recipe versions this service applies to a file of
    /// `format` with `extension`, or `None` when it cannot extract that format
    /// in this build, such as PDF without PDFium (SPEC-0008-R36, R38,
    /// ADR-0091).
    ///
    /// `extension` is in lowercase and without a dot, and empty for the format
    /// as a whole. Only [`TIFF_EXTENSIONS`] have versions of their own.
    fn recipe_versions(&self, format: DocumentFormat, extension: &str) -> Option<RecipeVersions>;
}

/// The extensions of TIFF. A TIFF is an [`DocumentFormat::Image`] with recipe
/// versions of its own, because it has pages (SPEC-0008-R38, ADR-0106).
pub const TIFF_EXTENSIONS: &[&str] = &["tif", "tiff"];

/// The two recipe versions of one format (SPEC-0008-R36, R38). A change that
/// only makes readable what was refused or without text raises the second one,
/// so that the files that have their text are not read again (ADR-0106).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RecipeVersions {
    /// A file with a passage is stale below this version.
    pub with_text: u32,
    /// A file without a passage is stale below this version, and every file is
    /// stamped with it. Never below `with_text`.
    pub without_text: u32,
}

impl RecipeVersions {
    /// One version for all files.
    #[must_use]
    pub const fn same(version: u32) -> Self {
        Self {
            with_text: version,
            without_text: version,
        }
    }

    /// Whether a file stamped `stored` must be read again. The store's stale
    /// query is the same rule in SQL (SPEC-0007-R62).
    #[must_use]
    pub const fn is_stale(self, stored: u32, has_passage: bool) -> bool {
        if has_passage {
            stored < self.with_text
        } else {
            stored < self.without_text
        }
    }
}

/// Which extraction recipe produced a file's stored text (SPEC-0008-R36,
/// ADR-0091). Version 1 is the output of 0.7.3 and earlier builds.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ExtractRecipe {
    /// The content-detected format that produced the text.
    pub format: DocumentFormat,
    /// The stamp: that format's [`RecipeVersions::without_text`] when the row
    /// was written, whatever the result of the reading was.
    pub version: u32,
}

/// Identifier of a versioned token estimator (SPEC-0008 §4.4).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize)]
pub struct EstimatorId {
    /// Estimator name.
    pub name: &'static str,
    /// Estimator version.
    pub version: u16,
}

impl EstimatorId {
    /// The versioned script-aware character estimator of §5.7 step 7.
    pub const CHARS_PER_TOKEN_V1: Self = Self {
        name: "chars-per-token",
        version: 1,
    };
}

/// The chunking recipe; from this alone the chunking key is derived
/// (SPEC-0008-R20).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ChunkRecipe {
    /// Recipe format version.
    pub format: u16,
    /// Versioned token estimator.
    pub estimator: EstimatorId,
    /// Target tokens per chunk.
    pub target_tokens: u32,
    /// Tokens repeated from the previous chunk.
    pub overlap_tokens: u32,
    /// Minimum tokens before a chunk merges with a neighbour.
    pub min_tokens: u32,
    /// Heading-path format version.
    pub heading_path_format: u16,
    /// Normalization format version.
    pub normalization_format: u16,
    /// Per-file chunk cap; `0` disables it (ADR-0058). The extraction budget
    /// is the content bound; semantic work has its own per-pass budget.
    pub max_chunks_per_file: u32,
}

impl ChunkRecipe {
    /// The §4.5 provisional defaults (parameters owned by WP-2.10).
    pub const DEFAULT: Self = Self {
        format: 1,
        estimator: EstimatorId::CHARS_PER_TOKEN_V1,
        target_tokens: 384,
        overlap_tokens: 48,
        min_tokens: 24,
        heading_path_format: 1,
        normalization_format: 1,
        max_chunks_per_file: 0,
    };

    /// Canonical JSON of the recipe; its blake3 is the chunking key.
    ///
    /// Keys are written in declaration order so the encoding is stable across
    /// builds and independent of serde. The embedding model, its revision, and
    /// its tokenizer revision are deliberately absent (SPEC-0008-R20).
    #[must_use]
    pub fn canonical_json(&self) -> String {
        format!(
            "{{\"format\":{},\"estimator\":{{\"name\":\"{}\",\"version\":{}}},\
             \"target_tokens\":{},\"overlap_tokens\":{},\"min_tokens\":{},\
             \"heading_path_format\":{},\"normalization_format\":{},\
             \"max_chunks_per_file\":{}}}",
            self.format,
            self.estimator.name,
            self.estimator.version,
            self.target_tokens,
            self.overlap_tokens,
            self.min_tokens,
            self.heading_path_format,
            self.normalization_format,
            self.max_chunks_per_file
        )
    }
}

/// One level of the in-document heading path (SPEC-0008-R18).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HeadingRef {
    /// One-based heading level.
    pub level: u8,
    /// In-document heading text; persisted only inside `heading_path`.
    pub text: String,
}

/// Where a chunk's text came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChunkSource {
    /// Extracted from the document's own text layer.
    Extracted,
    /// Transcribed by OCR (WP-3.8).
    Ocr,
}

/// One indexable chunk (SPEC-0008 §4.4).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chunk {
    /// Zero-based ordinal inside the file.
    pub ordinal: u32,
    /// Characters covered in [`ExtractedDocument::text`].
    pub span: TextSpan,
    /// Locator of the chunk's first block.
    pub locator: Option<Locator>,
    /// In-document heading path of the chunk's position.
    pub heading_path: Vec<HeadingRef>,
    /// Versioned, model-independent token estimate.
    pub token_estimate: u32,
    /// blake3 of the chunk text.
    pub text_hash: [u8; 32],
    /// Origin of the text.
    pub source: ChunkSource,
}

/// Counters for every reason the chunker can shorten a document
/// (SPEC-0008-R22). Model-max truncation is deliberately absent (R21).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChunkStats {
    /// Chunks produced.
    pub chunks: u32,
    /// Chunks merged because they were below `min_tokens`.
    pub merged_tiny: u32,
    /// Whether the per-file chunk cap was reached.
    pub capped: bool,
    /// Characters after the cap, never indexed.
    pub dropped_chars: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0008-R36, ADR-0091: a stored stamp names its format by label, so
    // every format's label parses back to it and labels are unique.
    #[test]
    fn document_format_label_round_trips_through_parse() {
        for format in DocumentFormat::ALL {
            assert_eq!(DocumentFormat::parse(format.label()), Some(format));
        }
        for format in supported_formats() {
            assert!(
                DocumentFormat::ALL.contains(&format),
                "{format:?} missing from ALL"
            );
        }
        assert_eq!(DocumentFormat::parse("not-a-format"), None);
        // A new variant must be added to ALL: this match has no wildcard arm.
        let count = DocumentFormat::ALL
            .iter()
            .filter(|format| match format {
                DocumentFormat::PlainText
                | DocumentFormat::Markdown
                | DocumentFormat::Html
                | DocumentFormat::Pdf
                | DocumentFormat::Docx
                | DocumentFormat::Xlsx
                | DocumentFormat::Xls
                | DocumentFormat::Pptx
                | DocumentFormat::Odt
                | DocumentFormat::Ods
                | DocumentFormat::Odp
                | DocumentFormat::Rtf
                | DocumentFormat::Epub
                | DocumentFormat::Eml
                | DocumentFormat::Mbox
                | DocumentFormat::Csv
                | DocumentFormat::Json
                | DocumentFormat::Jsonl
                | DocumentFormat::Xml
                | DocumentFormat::Yaml
                | DocumentFormat::Toml
                | DocumentFormat::Rst
                | DocumentFormat::Log
                | DocumentFormat::CodeText
                | DocumentFormat::Image => true,
            })
            .count();
        assert_eq!(count, 25);
    }

    // SPEC-0008-R7, ADR-0058: the PDF input cap covers the measured 259.1 MiB
    // document, and PDF gets the larger PDFium memory budget.
    #[test]
    fn pdf_input_and_memory_caps_cover_the_large_document_probe() {
        let pdf = ExtractLimits::for_format(DocumentFormat::Pdf);
        assert_eq!(pdf.max_input_bytes, 536_870_912);
        assert_eq!(pdf.max_memory_bytes, 1_073_741_824);
        assert_eq!(pdf.max_chars, 5_000_000);
        let text = ExtractLimits::for_format(DocumentFormat::PlainText);
        assert_eq!(text.max_input_bytes, 33_554_432);
        assert_eq!(text.max_memory_bytes, 536_870_912);
        assert_eq!(text.max_chars, 5_000_000);
    }

    // SPEC-0008 v0.21: ODS and ODP share the office input and memory caps and
    // expose lowercase labels.
    #[test]
    fn ods_and_odp_label_and_limits_match_office() {
        assert_eq!(DocumentFormat::Ods.label(), "ods");
        assert_eq!(DocumentFormat::Odp.label(), "odp");
        let office = ExtractLimits::for_format(DocumentFormat::Odt);
        for format in [DocumentFormat::Ods, DocumentFormat::Odp] {
            let limits = ExtractLimits::for_format(format);
            assert_eq!(limits.max_input_bytes, 134_217_728);
            assert_eq!(limits.max_memory_bytes, 536_870_912);
            assert_eq!(limits, office);
        }
    }

    // SPEC-0008-R4 v0.21: ODS and ODP are ZIP archive containers that fail
    // atomically.
    #[test]
    fn ods_and_odp_are_archive_containers() {
        assert!(DocumentFormat::Ods.is_archive_container());
        assert!(DocumentFormat::Odp.is_archive_container());
    }

    // SPEC-0008-R20: the recipe alone decides the key, so a model swap
    // cannot change it.
    #[test]
    fn model_swap_does_not_change_the_chunking_key() {
        let recipe = ChunkRecipe::DEFAULT;
        let json = recipe.canonical_json();
        assert!(!json.contains("model"), "json={json}");
        assert!(!json.contains("tokenizer"), "json={json}");
        assert!(!json.contains("revision"), "json={json}");
    }

    // SPEC-0008-R6: Appendix A is the single class and extension list.
    #[test]
    fn appendix_a_classifies_documents_and_code() {
        assert_eq!(
            classify_extension("PDF"),
            Some((DocumentFormat::Pdf, FileClass::Document))
        );
        assert_eq!(
            classify_extension(".md"),
            Some((DocumentFormat::Markdown, FileClass::Document))
        );
        assert_eq!(
            classify_extension("rs"),
            Some((DocumentFormat::CodeText, FileClass::Code))
        );
        assert_eq!(classify_extension("doc"), None);
        assert_eq!(
            classify_extension("ods"),
            Some((DocumentFormat::Ods, FileClass::Document))
        );
        assert_eq!(
            classify_extension("odp"),
            Some((DocumentFormat::Odp, FileClass::Document))
        );
        assert_eq!(classify_extension(""), None);
    }

    // SPEC-0008 Appendix A v0.21: `.ods` and `.odp` classify as office documents.
    #[test]
    fn ods_and_odp_classify_as_office_documents() {
        for extension in ["ods", "ODS", ".ods"] {
            assert_eq!(
                classify_extension(extension),
                Some((DocumentFormat::Ods, FileClass::Document)),
                "extension {extension}"
            );
        }
        for extension in ["odp", "ODP", ".odp"] {
            assert_eq!(
                classify_extension(extension),
                Some((DocumentFormat::Odp, FileClass::Document)),
                "extension {extension}"
            );
        }
    }

    // SPEC-0008 §4.5 v0.21: `.ods` and `.odp` share the 128 MiB office input cap.
    #[test]
    fn ods_and_odp_share_the_office_size_cap() {
        let office_cap = ExtractLimits::for_format(DocumentFormat::Docx).max_input_bytes;
        assert_eq!(office_cap, 134_217_728);
        assert_eq!(
            ExtractLimits::for_format(DocumentFormat::Ods).max_input_bytes,
            office_cap
        );
        assert_eq!(
            ExtractLimits::for_format(DocumentFormat::Odp).max_input_bytes,
            office_cap
        );
    }

    // SPEC-0008-R6, Appendix A v0.6: light-markup and text-data extensions are
    // documents routed to an existing text extractor.
    #[test]
    fn light_markup_and_text_data_extensions_are_documents() {
        let expected: &[(&str, DocumentFormat)] = &[
            ("adoc", DocumentFormat::PlainText),
            ("asciidoc", DocumentFormat::PlainText),
            ("typ", DocumentFormat::PlainText),
            ("tex", DocumentFormat::PlainText),
            ("latex", DocumentFormat::PlainText),
            ("ltx", DocumentFormat::PlainText),
            ("bib", DocumentFormat::PlainText),
            ("texi", DocumentFormat::PlainText),
            ("texinfo", DocumentFormat::PlainText),
            ("org", DocumentFormat::PlainText),
            ("textile", DocumentFormat::PlainText),
            ("wiki", DocumentFormat::PlainText),
            ("mediawiki", DocumentFormat::PlainText),
            ("creole", DocumentFormat::PlainText),
            ("pod", DocumentFormat::PlainText),
            ("rdoc", DocumentFormat::PlainText),
            ("t2t", DocumentFormat::PlainText),
            ("fountain", DocumentFormat::PlainText),
            ("nfo", DocumentFormat::PlainText),
            ("srt", DocumentFormat::PlainText),
            ("vtt", DocumentFormat::PlainText),
            ("sbv", DocumentFormat::PlainText),
            ("ass", DocumentFormat::PlainText),
            ("ssa", DocumentFormat::PlainText),
            ("tsv", DocumentFormat::PlainText),
            ("ics", DocumentFormat::PlainText),
            ("vcf", DocumentFormat::PlainText),
            ("mkd", DocumentFormat::Markdown),
            ("mkdn", DocumentFormat::Markdown),
            ("mdown", DocumentFormat::Markdown),
            ("mdwn", DocumentFormat::Markdown),
            ("mkdown", DocumentFormat::Markdown),
            ("markdn", DocumentFormat::Markdown),
            ("mdtxt", DocumentFormat::Markdown),
            ("mdtext", DocumentFormat::Markdown),
            ("mdx", DocumentFormat::Markdown),
            ("rmd", DocumentFormat::Markdown),
            ("qmd", DocumentFormat::Markdown),
            ("xhtml", DocumentFormat::Html),
            ("xht", DocumentFormat::Html),
            ("shtml", DocumentFormat::Html),
            ("shtm", DocumentFormat::Html),
            ("rss", DocumentFormat::Xml),
            ("atom", DocumentFormat::Xml),
            ("opml", DocumentFormat::Xml),
            ("xlf", DocumentFormat::Xml),
            ("xliff", DocumentFormat::Xml),
            ("dita", DocumentFormat::Xml),
            ("ditamap", DocumentFormat::Xml),
            ("dbk", DocumentFormat::Xml),
            ("fb2", DocumentFormat::Xml),
            ("geojson", DocumentFormat::Json),
            ("json5", DocumentFormat::Json),
            ("jsonc", DocumentFormat::Json),
            ("ndjson", DocumentFormat::Jsonl),
            ("livemd", DocumentFormat::Markdown),
            ("xhtm", DocumentFormat::Html),
            ("jsonld", DocumentFormat::Json),
            ("rest", DocumentFormat::Rst),
        ];
        for (extension, format) in expected {
            assert_eq!(
                classify_extension(extension),
                Some((*format, FileClass::Document)),
                "extension {extension}"
            );
        }
    }

    // SPEC-0008 Appendix A v0.19: `.mhtml` and `.mhtm` classify under Html
    // with the existing 32 MiB input cap.
    #[test]
    fn mhtml_and_mhtm_classify_as_html_with_32mib_cap() {
        for extension in ["mhtml", "mhtm", "MHTML", "MHTM", ".mhtml"] {
            assert_eq!(
                classify_extension(extension),
                Some((DocumentFormat::Html, FileClass::Document)),
                "extension {extension}"
            );
        }
        assert_eq!(
            ExtractLimits::for_format(DocumentFormat::Html).max_input_bytes,
            32 * 1024 * 1024
        );
    }

    // SPEC-0008-R6, Appendix A v0.16 (ADR-0075): expanded code extensions
    // classify as opt-in CodeText.
    #[test]
    fn expanded_code_extensions_classify_as_code_and_stay_opt_in() {
        for extension in [
            "hh", "hxx", "m", "mm", "cu", "cuh", "zig", "groovy", "proto", "v", "sv", "glsl",
            "hlsl", "wgsl", "fish", "ksh", "awk", "psd1", "ex", "exs", "nim", "cr", "cmake", "mk",
            "tf", "hcl", "nix", "graphql", "gql", "tcl", "f08", "f18", "hs", "ada", "adb", "ads",
            "vhdl", "elm", "pas", "dpr", "s", "erl", "hrl", "clj", "cljs", "cljc", "lisp", "scm",
            "el",
        ] {
            assert_eq!(
                classify_extension(extension),
                Some((DocumentFormat::CodeText, FileClass::Code)),
                "extension {extension}"
            );
            assert_eq!(
                classify_extension(&extension.to_ascii_uppercase()),
                Some((DocumentFormat::CodeText, FileClass::Code)),
                "uppercase extension {extension}"
            );
        }
    }

    // SPEC-0008 Appendix A v0.18 (ADR-0079): `.vhd` is retired due to Windows
    // Virtual Hard Disk collisions; `.vhdl` remains supported.
    #[test]
    fn appendix_a_excludes_vhd_and_keeps_vhdl() {
        assert_eq!(classify_extension("vhd"), None);
        assert_eq!(classify_extension("VHD"), None);
        assert_eq!(
            classify_extension("vhdl"),
            Some((DocumentFormat::CodeText, FileClass::Code))
        );
    }

    // SPEC-0008-R33 (ADR-0078): standalone image extensions classify as opt-in Image.
    #[test]
    fn image_extensions_classify_as_opt_in_image() {
        for extension in ["png", "jpg", "jpeg", "webp", "tif", "tiff", "bmp"] {
            assert_eq!(
                classify_extension(extension),
                Some((DocumentFormat::Image, FileClass::Image)),
                "extension {extension}"
            );
            assert_eq!(
                classify_extension(&extension.to_ascii_uppercase()),
                Some((DocumentFormat::Image, FileClass::Image)),
                "uppercase extension {extension}"
            );
        }
        // AVIF and HEIC/HEIF are postponed per ADR-0078.
        for postponed in ["avif", "heic", "heif", "gif", "ico"] {
            assert_eq!(classify_extension(postponed), None, "extension {postponed}");
        }
    }

    // SPEC-0008-R6, SPEC-0007-R40: binaries, archives, and unsupported media are outside
    // Appendix A, so they are never enqueued.
    #[test]
    fn binaries_archives_and_media_are_never_classified() {
        for extension in [
            "exe", "dll", "so", "dylib", "sys", "msi", "bin", "zip", "7z", "rar", "gz", "tar",
            "gif", "avif", "heic", "mp3", "mp4", "mkv", "db", "sqlite", "env",
        ] {
            assert_eq!(classify_extension(extension), None, "extension {extension}");
        }
    }

    // SPEC-0008-R39: a data file is a document that is read like every other
    // one of its format; only its vectors are left out.
    #[test]
    fn every_data_extension_is_a_supported_document() {
        for extension in DATA_EXTENSIONS {
            let (_, class) = classify_extension(extension).expect("in Appendix A");
            assert_eq!(class, FileClass::Document, "extension {extension}");
            assert!(is_data_extension(extension), "extension {extension}");
            assert!(
                is_data_extension(&extension.to_ascii_uppercase()),
                "extension {extension} in capitals"
            );
        }
        for extension in ["txt", "md", "pdf", "docx", "xlsx", "ods", "rs", "js", ""] {
            assert!(!is_data_extension(extension), "extension {extension}");
        }
    }

    // SPEC-0008-R6: every extension appears exactly once.
    #[test]
    fn appendix_a_lists_each_extension_once() {
        let mut seen = Vec::new();
        for entry in SUPPORTED_EXTENSIONS {
            assert!(
                !seen.contains(&entry.extension),
                "duplicate extension {}",
                entry.extension
            );
            assert_eq!(entry.extension, entry.extension.to_ascii_lowercase());
            seen.push(entry.extension);
        }
    }

    // SPEC-0008-R23: a provenance change requires a re-OCR.
    #[test]
    fn provenance_change_requires_reocr_and_equal_provenance_does_not() {
        let record = OcrProvenance {
            engine_id: "pp-ocr".to_string(),
            engine_revision: "r1".to_string(),
            preprocessing_version: 1,
            pages: vec![OcrPageRecord {
                page: 2,
                mean_confidence: Some(0.94),
            }],
        };
        assert!(!record.clone().requires_reocr(&record));
        let mut other = record.clone();
        other.engine_revision = "r2".to_string();
        assert!(record.requires_reocr(&other));
        let mut other = record.clone();
        other.preprocessing_version = 2;
        assert!(record.requires_reocr(&other));
        let mut other = record.clone();
        other.engine_id = "other".to_string();
        assert!(record.requires_reocr(&other));
    }

    // SPEC-0008-R23: the record keeps page granularity.
    #[test]
    fn ocr_provenance_records_page_granularity() {
        let record = OcrProvenance {
            engine_id: "pp-ocr".to_string(),
            engine_revision: "r1".to_string(),
            preprocessing_version: 1,
            pages: vec![
                OcrPageRecord {
                    page: 1,
                    mean_confidence: None,
                },
                OcrPageRecord {
                    page: 3,
                    mean_confidence: Some(0.5),
                },
            ],
        };
        assert_eq!(record.pages.len(), 2);
        assert_eq!(record.pages[1].page, 3);
    }

    // SPEC-0008-R9: the error display carries no text, name, or path.
    #[test]
    fn extraction_errors_contain_no_sentinels() {
        let errors = [
            ExtractError::Unsupported {
                format: DocumentFormat::Docx,
            },
            ExtractError::Malformed {
                format: DocumentFormat::Pdf,
                stage: ParseStage::Open,
            },
            ExtractError::Encrypted {
                format: DocumentFormat::Pdf,
            },
            ExtractError::TooLarge { limit_bytes: 4096 },
            ExtractError::TooManyChars {
                limit_chars: 10,
                observed_chars: 11,
            },
            ExtractError::Binary,
            ExtractError::Empty,
            ExtractError::ImageOnly,
            ExtractError::Timeout {
                stage: ParseStage::Parse,
            },
            ExtractError::MemoryLimit { limit_bytes: 1024 },
            ExtractError::PanicContained,
            ExtractError::Cancelled,
            ExtractError::OcrUnavailable,
            ExtractError::WorkerExited { code: 3 },
            ExtractError::Io {
                kind: std::io::ErrorKind::PermissionDenied,
            },
        ];
        for error in errors {
            let text = error.to_string();
            assert!(!text.is_empty());
            for sentinel in ["secret", "C:\\", "/home/", "user", ".txt"] {
                assert!(!text.contains(sentinel), "{text} leaked {sentinel}");
            }
        }
    }
}
