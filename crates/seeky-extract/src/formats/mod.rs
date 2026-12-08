//! Format extractor families (SPEC-0008 §4.2, Appendix B).

pub(crate) mod code;
pub(crate) mod epub;
pub(crate) mod html;
pub(crate) mod image;
pub(crate) mod mail;
pub(crate) mod markdown;
pub(crate) mod mime;
pub(crate) mod odf;
pub(crate) mod office;
pub(crate) mod pdf;
pub(crate) mod rtf;
pub(crate) mod sheets;
pub(crate) mod text;

pub(crate) use code::CodeExtractor;
pub(crate) use epub::EpubExtractor;
pub(crate) use html::HtmlExtractor;
pub(crate) use image::ImageExtractor;
pub(crate) use mail::MailExtractor;
pub(crate) use markdown::MarkdownExtractor;
pub(crate) use odf::{OdpExtractor, OdsExtractor};
pub(crate) use office::{DocxExtractor, OdtExtractor, PptxExtractor};
pub(crate) use pdf::PdfExtractor;
pub(crate) use rtf::RtfExtractor;
pub(crate) use sheets::SheetExtractor;
pub(crate) use text::TextExtractor;
