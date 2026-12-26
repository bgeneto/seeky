//! Questions made from the files of an index or of a corpus, each with its
//! known target (SPEC-0003-R46, SPEC-0004-R30 and R31). `desk-check` and the
//! drafting of `sdc-desk-v1` call this one maker, so they measure the same
//! kinds of questions.
//!
//! The maker reads no database and opens no engine. The words of a question
//! may be of a person: nothing here logs them, and no `Debug` or error text
//! has them.

mod census;
mod check;
mod kinds;
mod select;
mod unanswered;
mod words;

use crate::Result;
use seeky_eval::{AnswerUnit, QueryKind};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;

pub(crate) use census::has_no_text;
pub use unanswered::{ValueChange, in_one_place, long_words, text_key, value_changes};
pub(crate) use words::is_function_word;

/// The seed of the questions when none is given.
pub const DEFAULT_QUESTION_SEED: &str = "sdc-desk-v1";

/// The kinds that a rule makes. The other kinds are written by a model or a
/// person.
pub const RULE_KINDS: [QueryKind; 16] = [
    QueryKind::Name,
    QueryKind::NoText,
    QueryKind::NameAndDetail,
    QueryKind::Title,
    QueryKind::TitleAndDetail,
    QueryKind::Folder,
    QueryKind::Copies,
    QueryKind::Scan,
    QueryKind::Data,
    QueryKind::QuotesAndMinus,
    QueryKind::OtherLanguages,
    QueryKind::Content,
    QueryKind::NumberSwapped,
    QueryKind::FunctionWords,
    QueryKind::CodeNumber,
    QueryKind::TypedFilter,
];

/// What a file is, by its extension.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileKind {
    Document,
    Code,
    Data,
    Image,
}

impl FileKind {
    #[must_use]
    pub fn of_extension(extension: &str) -> Self {
        const CODE: &str = "c h cpp hpp cc cxx hh cs java kt go rs py pyw js jsx mjs cjs ts tsx \
            rb php pl lua r jl swift scala dart sh bash zsh ps1 psm1 bat cmd vbs sql f for f77 \
            f90 f95 f03 asm m css scss vue ipynb";
        const DATA: &str = "xml json csv tsv yaml yml toml ini cfg conf log lock properties env \
            geojson svg xsd xsl plist";
        const IMAGE: &str = "png jpg jpeg gif bmp tif tiff webp";
        let extension = extension.to_ascii_lowercase();
        let is_in = |list: &str| list.split_whitespace().any(|known| known == extension);
        if is_in(CODE) {
            Self::Code
        } else if is_in(DATA) {
            Self::Data
        } else if is_in(IMAGE) {
            Self::Image
        } else {
            Self::Document
        }
    }
}

/// What the maker reads of one file.
pub struct DeskFile<'a> {
    /// Given by the source, unique.
    pub number: u32,
    /// Equal for exact copies, unique otherwise.
    pub family: u64,
    pub kind: FileKind,
    /// The name without its extension.
    pub stem: &'a str,
    /// Lower case.
    pub extension: &'a str,
    /// From the root down, the name of the root first.
    pub folders: &'a [&'a str],
    /// Its text comes from text recognition: a scan.
    pub recognized: bool,
    /// BCP-47.
    pub language: Option<&'a str>,
    pub bytes: u64,
    pub passages: &'a [&'a str],
    /// A question may be made from this file. A file where this is `false` is
    /// still a rival of every question: its words count, and a search can give
    /// it.
    pub may_be_asked_about: bool,
}

/// The files, in the same order every time; the maker reads them more than
/// once.
pub trait DeskSource {
    /// # Errors
    ///
    /// When the files cannot be read.
    fn visit(&self, each: &mut dyn FnMut(&DeskFile<'_>)) -> Result<()>;
}

#[derive(Clone, Eq, PartialEq)]
pub struct DeskQuestion {
    pub kind: QueryKind,
    pub text: String,
    /// `pt`, `en`, or the language of the file.
    pub language: &'static str,
    pub answer: AnswerUnit,
    /// The files of the family of the target, or one file.
    pub targets: Vec<u32>,
    /// File and passage that have the words, when a passage has them.
    pub evidence: Option<(u32, usize)>,
}

impl fmt::Debug for DeskQuestion {
    /// The kind and the number of words: the words may be of a person.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeskQuestion")
            .field("kind", &self.kind)
            .field("words", &query_words(&self.text))
            .finish_non_exhaustive()
    }
}

/// The words of a question as a person types them. A filter is not one.
#[must_use]
pub fn query_words(text: &str) -> usize {
    text.split_whitespace()
        .filter(|word| !word.starts_with("ext:"))
        .count()
}

/// How many questions each rule-made kind has, also the kinds with none. A kind
/// with fewer candidates than asked for gives fewer.
#[must_use]
pub fn count_per_kind(questions: &[DeskQuestion]) -> BTreeMap<QueryKind, usize> {
    let mut counts: BTreeMap<QueryKind, usize> =
        RULE_KINDS.into_iter().map(|kind| (kind, 0)).collect();
    for question in questions {
        *counts.entry(question.kind).or_default() += 1;
    }
    counts
}

/// At most `per_kind` questions of each kind of [`RULE_KINDS`]. No file but the
/// targets answers a question. The same files and seed give the same questions,
/// in whatever order the files come.
///
/// The source is read three times, one file after the other, so one thread does
/// all the work.
///
/// # Errors
///
/// When the source cannot be read, or gives two files the same number.
pub fn make_questions(
    source: &dyn DeskSource,
    per_kind: usize,
    seed: &str,
) -> Result<Vec<DeskQuestion>> {
    let census = census::Census::take(source)?;
    let mut pools = select::Pools::new(per_kind, seed);
    source.visit(&mut |file| pools.offer(&census, file))?;
    let seed_key = pools.seed_key;
    let (mut candidates, origins) = pools.into_candidates();
    check::check(source, &census, &mut candidates, seed_key)?;
    Ok(select::select(&census, candidates, &origins, per_kind))
}

/// The proportions of a set of files, to compare a corpus with a real desk
/// (SPEC-0004-R28). The shares are from 0 to 1. The files that no question may
/// be made from are not of the set.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DeskProportions {
    pub files: u64,
    pub passages: u64,
    /// Share of the files of each kind.
    pub documents: f64,
    pub code: f64,
    pub data: f64,
    pub images: f64,
    /// Share of the files that have an exact copy and have text.
    pub copies_with_text: f64,
    /// Share of the files with no passage.
    pub without_passages: f64,
    /// Share of the passages that are in files of more than 50 passages.
    pub passages_in_long_files: f64,
    /// Share of the document names with a small letter before a capital.
    pub glued_names: f64,
    /// Share of the document names with letters and digits in one word.
    pub letters_and_digits_names: f64,
}

/// # Errors
///
/// When the source cannot be read.
pub fn proportions(source: &dyn DeskSource) -> Result<DeskProportions> {
    let mut found = DeskProportions::default();
    let mut kinds = [0_u64; 4];
    let (mut without, mut long, mut glued, mut mixed) = (0_u64, 0_u64, 0_u64, 0_u64);
    // Family to its files, and its files with text.
    let mut families: std::collections::HashMap<u64, (u64, u64)> = Default::default();
    source.visit(&mut |file| {
        if !file.may_be_asked_about {
            return;
        }
        let passages = file.passages.len() as u64;
        let has_text = !census::has_no_text(file.passages);
        found.files += 1;
        found.passages += passages;
        kinds[file.kind as usize] += 1;
        without += u64::from(!has_text);
        if passages > 50 {
            long += passages;
        }
        if file.kind == FileKind::Document {
            glued += u64::from(is_glued(file.stem));
            mixed += u64::from(
                words::words(file.stem)
                    .any(|word| word.chars().any(char::is_alphabetic) && words::digits(word) > 0),
            );
        }
        let family = families.entry(file.family).or_default();
        family.0 += 1;
        family.1 += u64::from(has_text);
    })?;
    let share = |part: u64, all: u64| {
        if all == 0 {
            0.0
        } else {
            part as f64 / all as f64
        }
    };
    let copies = families
        .values()
        .filter(|(files, _)| *files > 1)
        .map(|(_, with_text)| with_text)
        .sum();
    let [documents, code, data, images] = kinds;
    found.documents = share(documents, found.files);
    found.code = share(code, found.files);
    found.data = share(data, found.files);
    found.images = share(images, found.files);
    found.copies_with_text = share(copies, found.files);
    found.without_passages = share(without, found.files);
    found.passages_in_long_files = share(long, found.passages);
    found.glued_names = share(glued, documents);
    found.letters_and_digits_names = share(mixed, documents);
    Ok(found)
}

fn is_glued(stem: &str) -> bool {
    stem.chars()
        .zip(stem.chars().skip(1))
        .any(|(before, after)| before.is_lowercase() && after.is_uppercase())
}
