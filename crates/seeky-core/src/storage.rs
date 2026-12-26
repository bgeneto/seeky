//! Storage and index contracts shared by `seeky-store`, `seeky-search`, and
//! `seeky-engine` (SPEC-0006 sections 4.3, 4.4, and 4.6).
//!
//! The identifiers, the generation/recipe types, the index backend traits and
//! their retrieval types, the hydration seam the search pipeline needs, and the
//! typed error and event enums live here. The concrete store (schema, writer,
//! readers, as-built backends) lives in `seeky-store`.
//!
//! `Metric`, `Modality`, `ChannelId`, and `SpaceRecipe` are declared once in
//! [`crate::infer`] (SPEC-0005) and re-exported here so both specs share one
//! definition.

use serde::{Deserialize, Serialize};

pub use crate::infer::{ChannelId, Metric, Modality, SpaceRecipe};
use crate::{Concept, ConceptKind, IdentifierContext, WordStart};
use std::fmt;
use std::sync::Arc;

/// Internal, stable file identifier (renames keep it).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileId(pub i64);

/// Retrieval unit: one passage of one file and chunking.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PassageId(pub i64);

/// Retrieval unit: one visual unit of one file (SPEC-0006-R25).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VisualUnitId(pub i64);

/// What kind of visual unit a row of `visual_units` describes
/// (SPEC-0006 section 4.2, ADR-0023 decision 1.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualUnitKind {
    /// A whole still image file.
    Image,
    /// One slide of a presentation.
    Slide,
    /// One embedded figure of a document.
    Figure,
    /// One region of a rendered page.
    PageRegion,
}

impl VisualUnitKind {
    /// Store representation used by the `visual_units.kind` column.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Slide => "slide",
            Self::Figure => "figure",
            Self::PageRegion => "page_region",
        }
    }

    /// Parse the store representation.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "image" => Some(Self::Image),
            "slide" => Some(Self::Slide),
            "figure" => Some(Self::Figure),
            "page_region" => Some(Self::PageRegion),
            _ => None,
        }
    }
}

/// Where a retrieval unit came from inside its file (SPEC-0006 section 4.2).
///
/// Passages and visual units share one locator vocabulary so a caller can
/// resolve a hit without knowing the channel that produced it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Locator {
    /// A page of a paginated document.
    Page {
        /// One-based page number.
        page: i64,
    },
    /// A slide of a presentation.
    Slide {
        /// One-based slide number.
        slide: i64,
    },
    /// A cell of a spreadsheet.
    SheetCell {
        /// One-based sheet number.
        sheet: i64,
        /// Zero-based row.
        row: i64,
        /// Zero-based column.
        col: i64,
    },
    /// A line of a plain-text or source file.
    Line {
        /// One-based line number.
        line: i64,
    },
    /// A rectangular region of a rendered page.
    Region {
        /// One-based page number.
        page: i64,
        /// Left edge in pixels.
        x: u32,
        /// Top edge in pixels.
        y: u32,
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
    },
}

/// One visual unit of one file (SPEC-0006-R25, ADR-0023 decision 1.1).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VisualUnit {
    /// Retrieval-unit identifier.
    pub id: VisualUnitId,
    /// Owning file.
    pub file: FileId,
    /// Ordinal inside the file.
    pub ordinal: i64,
    /// Image, slide, figure, or page region.
    pub kind: VisualUnitKind,
    /// Where the unit sits in its file.
    pub locator: Locator,
    /// Pixel width when known.
    pub width: Option<u32>,
    /// Pixel height when known.
    pub height: Option<u32>,
    /// Content hash of the unit's bytes (blake3).
    pub content_hash: Vec<u8>,
}

/// Index generation identifier; one lineage per channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GenerationId(pub i64);

/// A sorted, deduplicated set of file IDs (SPEC-0006 section 4.4).
///
/// The store builds it from a SPEC-0002 metadata filter so a backend can apply
/// the whole predicate set as one push-down unit.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileSet {
    ids: Vec<FileId>,
}

impl FileSet {
    /// Build a set from any order, sorting and deduplicating.
    #[must_use]
    pub fn new(mut ids: Vec<FileId>) -> Self {
        ids.sort();
        ids.dedup();
        Self { ids }
    }

    /// Contained IDs in ascending order.
    #[must_use]
    pub fn ids(&self) -> &[FileId] {
        &self.ids
    }

    /// Whether the set contains one file.
    #[must_use]
    pub fn contains(&self, id: FileId) -> bool {
        self.ids.binary_search(&id).is_ok()
    }

    /// Number of files.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether the set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Sorted intersection of two file sets.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Self {
        let mut out = Vec::with_capacity(self.ids.len().min(other.ids.len()));
        let (mut i, mut j) = (0, 0);
        while i < self.ids.len() && j < other.ids.len() {
            match self.ids[i].cmp(&other.ids[j]) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    out.push(self.ids[i]);
                    i += 1;
                    j += 1;
                }
            }
        }
        Self { ids: out }
    }

    /// Sorted union of two file sets.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let mut out = Vec::with_capacity(self.ids.len() + other.ids.len());
        let (mut i, mut j) = (0, 0);
        while i < self.ids.len() && j < other.ids.len() {
            match self.ids[i].cmp(&other.ids[j]) {
                std::cmp::Ordering::Less => {
                    out.push(self.ids[i]);
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    out.push(other.ids[j]);
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    out.push(self.ids[i]);
                    i += 1;
                    j += 1;
                }
            }
        }
        out.extend_from_slice(&self.ids[i..]);
        out.extend_from_slice(&other.ids[j..]);
        Self { ids: out }
    }

    /// Sorted difference (`self \ other`) of two file sets.
    #[must_use]
    pub fn difference(&self, other: &Self) -> Self {
        let mut out = Vec::with_capacity(self.ids.len());
        let (mut i, mut j) = (0, 0);
        while i < self.ids.len() && j < other.ids.len() {
            match self.ids[i].cmp(&other.ids[j]) {
                std::cmp::Ordering::Less => {
                    out.push(self.ids[i]);
                    i += 1;
                }
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
            }
        }
        out.extend_from_slice(&self.ids[i..]);
        Self { ids: out }
    }
}

/// One hydrated passage plus the file metadata a search hit needs
/// (SPEC-0006 section 4.5).
#[derive(Clone, Debug)]
pub struct ChunkContext {
    /// The unit that this context belongs to.
    pub unit: UnitRef,
    /// Public opaque document identifier.
    pub doc_id: String,
    /// File title.
    pub title: String,
    /// Absolute indexed path.
    pub path: String,
    /// Lowercase extension without a dot.
    pub ext: String,
    /// Passage text.
    pub text: String,
    /// Page number when known.
    pub page: Option<i64>,
    /// Start character offset.
    pub start: i64,
    /// End character offset.
    pub end: i64,
    /// Indexed size in bytes.
    pub size: i64,
    /// Indexed modified time in UTC nanoseconds.
    pub modified_ns: i64,
    /// Modality of the retrieval unit (SPEC-0006-R25).
    pub modality: Modality,
    /// Whether the file's source coverage is incomplete (ADR-0058).
    pub partial: bool,
    /// Why the file's source coverage is incomplete, when known (ADR-0058).
    pub partial_reason: Option<crate::extraction::PartialReason>,
    /// Where the unit sits inside its file, when the extractor recorded it.
    pub locator: Option<Locator>,
    /// Hidden deterministic document context (`files.doc_context`, ADR-0077)
    /// hydrated for passage `ordinal = 0` so the cross-encoder reranker can
    /// score bilingual date context without leaking it into snippets.
    pub doc_context: Option<String>,
}

/// Monotonic store commit sequence.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ChangeSeq(pub u64);

impl ChangeSeq {
    /// Next sequence value.
    #[must_use]
    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Which derived index a failure refers to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexKind {
    /// FTS5 lexical index.
    Lexical,
    /// Filename/path index.
    Filename,
    /// Dense vector index.
    Vector,
}

/// A retrieval unit returned by a backend (SPEC-0006 section 4.4).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "id")]
pub enum UnitRef {
    /// A passage of the text channel.
    Passage(PassageId),
    /// A visual unit of an image-modality channel.
    Visual(VisualUnitId),
    /// A file without a passage, found by its name (SPEC-0006-R72). It is a
    /// result of the text path: it has a name, but no text and no vector.
    File(FileId),
}

impl UnitRef {
    /// Modality this unit belongs to (SPEC-0006-R25, R27).
    #[must_use]
    pub fn modality(self) -> Modality {
        match self {
            Self::Passage(_) | Self::File(_) => Modality::Text,
            Self::Visual(_) => Modality::Image,
        }
    }

    /// The passage of this unit, or `None` for every other kind of unit.
    ///
    /// Digests, vectors, and hydration exist for passages only, and are asked
    /// for through this.
    #[must_use]
    pub fn passage(self) -> Option<PassageId> {
        match self {
            Self::Passage(id) => Some(id),
            Self::Visual(_) | Self::File(_) => None,
        }
    }

    /// The file of a unit without a passage, or `None` for every other kind of
    /// unit.
    #[must_use]
    pub fn file(self) -> Option<FileId> {
        match self {
            Self::File(id) => Some(id),
            Self::Passage(_) | Self::Visual(_) => None,
        }
    }

    /// Raw unit identifier.
    #[must_use]
    pub fn id(self) -> i64 {
        match self {
            Self::Passage(id) => id.0,
            Self::Visual(id) => id.0,
            Self::File(id) => id.0,
        }
    }
}

/// One file that the filename index returns (SPEC-0006-R72).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NameHit {
    /// The file of the name.
    pub file: FileId,
    /// The first passage of the file, or [`UnitRef::File`] when it has none.
    pub unit: UnitRef,
    /// Finite score; higher is better.
    pub score: f32,
    /// Whether the name, the extension, and the folders together hold every
    /// word of the query, and the name at least one of them (SPEC-0010-R71).
    pub every_word: bool,
}

/// What a search by names found.
#[derive(Clone, Default)]
pub struct NameAnswer {
    /// Best first (SPEC-0006-R21).
    pub files: Vec<NameHit>,
    /// What the search read, kept for the score. `None` from a backend that
    /// cannot give it (a fake, the substring mode, a challenger).
    pub evidence: Option<std::sync::Arc<dyn NameEvidence>>,
}

/// An answer with nothing kept for the score.
impl From<Vec<NameHit>> for NameAnswer {
    fn from(files: Vec<NameHit>) -> Self {
        Self {
            files,
            evidence: None,
        }
    }
}

/// Only how much was found (SPEC-0017).
impl fmt::Debug for NameAnswer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NameAnswer")
            .field("files", &self.files.len())
            .field("evidence", &self.evidence.is_some())
            .finish()
    }
}

/// What the names have of the words of one search, for any file of the index,
/// also one that the search did not return (SPEC-0006-R75). It answers from the
/// state that the search read.
pub trait NameEvidence: Send + Sync {
    /// The counts of `files`, in the order in which they are asked. A file that
    /// the names do not have gets zeros.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn counts(&self, files: &[FileId]) -> Result<NameCounts, IndexError>;
}

/// The counts of names and folders for one query (SPEC-0006-R75). A concept is
/// one of [`FilenameQuery::concepts`].
#[derive(Clone, Default, PartialEq)]
pub struct NameCounts {
    /// Files of the index.
    pub files: u64,
    /// Average number of words of a file name without its extension; 0 without
    /// a file.
    pub average_words: f64,
    /// Files of the index that have a passage.
    pub files_with_text: u64,
    /// For each concept, in the order of the query, the files whose name or
    /// folders have it.
    pub with: Vec<u64>,
    /// For each asked file, the words of its name without the extension.
    pub words: Vec<u32>,
    /// For each asked file and concept, the words of its name that have it: one
    /// row of `with.len()` numbers for each file.
    pub in_names: Vec<u32>,
    /// The same for its folders below the registered folder.
    pub in_folders: Vec<u32>,
}

/// Only how many files and concepts the counts are of (SPEC-0017).
impl fmt::Debug for NameCounts {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NameCounts")
            .field("files", &self.files)
            .field("asked", &self.words.len())
            .field("concepts", &self.with.len())
            .finish()
    }
}

/// One scored retrieval unit; `score` is finite and higher is better.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scored<U> {
    /// Retrieval unit.
    pub unit: U,
    /// Finite score; higher is better.
    pub score: f32,
}

/// Which first-stage retriever produced one ranking (SPEC-0006-R30).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetrieverKind {
    /// Lexical (BM25/FTS) passages.
    Lexical,
    /// Filename/path files.
    Filename,
    /// Dense vectors of one embedding instance.
    Dense,
}

/// Provenance of one first-stage ranking (SPEC-0006-R30).
///
/// Fusion consumes ranks, so a ranking is tagged with where it came from
/// instead of carrying raw scores that are not comparable across modalities.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct RankingTag {
    /// Retriever that produced the ranking.
    pub retriever: RetrieverKind,
    /// Channel the retriever belongs to.
    pub channel: ChannelId,
    /// Modality of the ranked units.
    pub modality: Modality,
}

/// One ranked unit list; only order is normative (SPEC-0006-R27, R30).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaggedRanking {
    /// Where the ranking came from.
    pub tag: RankingTag,
    /// Units in rank order, best first.
    pub units: Vec<UnitRef>,
}

impl TaggedRanking {
    /// Build a ranking from backend hits, discarding their raw scores.
    ///
    /// Scores from different instances (and never from different modalities)
    /// are not comparable, so fusion keeps only the order the backend
    /// established (ADR-0023 decision 1.5).
    #[must_use]
    pub fn from_scored(tag: RankingTag, hits: &[Scored<UnitRef>]) -> Self {
        Self {
            tag,
            units: hits.iter().map(|hit| hit.unit).collect(),
        }
    }

    /// Number of ranked units.
    #[must_use]
    pub fn len(&self) -> usize {
        self.units.len()
    }

    /// Whether the ranking is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }
}

/// The units a retrieval may return (SPEC-0006-R22).
#[derive(Clone, Copy, Debug)]
pub enum UnitFilter<'a> {
    /// No restricted set.
    All,
    /// Only units of these files; the store builds the set from SPEC-0002
    /// filters.
    Files(&'a FileSet),
}

/// Identity and capabilities of one index instance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackendDescriptor {
    /// Component kind.
    pub kind: IndexKind,
    /// Backend name (`fts5`, `sql-filename`, `exact-f32`).
    pub backend: &'static str,
    /// Backend version; a bump invalidates build keys.
    pub backend_version: u32,
    /// Content-addressed build key of the instance.
    pub build_key: String,
    /// Whether the backend applies a [`UnitFilter`] before its candidate cap.
    pub supports_pushdown: bool,
}

/// The recorded embedding space of one vector instance (SPEC-0006-R24).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VectorSpace {
    /// Space key of the embedding space.
    pub space_key: String,
    /// Parity group the space belongs to.
    pub parity_group: String,
    /// Modality this instance embeds.
    pub modality: Modality,
    /// Recorded dimension; never a constant.
    pub dimension: u32,
    /// Element encoding (`f32le` as built).
    pub encoding: String,
    /// Similarity metric of the space.
    pub metric: Metric,
}

/// The words of a query for the full text (SPEC-0006 section 4.4).
#[derive(Clone)]
pub struct LexicalQuery {
    /// The words with their forms (SPEC-0010-R78), at most
    /// [`crate::MAX_CONCEPTS`]. Text of the query: never logged.
    pub concepts: Vec<Concept>,
    /// The function words that are no concept, folded (SPEC-0010-R81).
    pub function_words: Vec<String>,
    /// How the other words take part in a query with a code (SPEC-0010-R70).
    pub context: IdentifierContext,
    /// `k1` and `b` of the scorer (SPEC-0010-R34).
    pub bm25: Bm25Parameters,
    /// The score of SPEC-0010-R85 orders the results: no concept is required,
    /// also no code, and `context` requires none. The cut at the depth takes
    /// the passages with more codes of the query first (R88), then by score,
    /// then by ID.
    pub codes_first: bool,
    /// No limit for common words (ADR-0070, ADR-0104): every word is searched,
    /// as it is written. For a measurement only; a search of the application
    /// never sets it.
    pub every_word: bool,
}

impl LexicalQuery {
    /// A query of the words of `words`, cut at white space: each one is a
    /// concept with itself as its only form, and every one has `start`. The
    /// words are taken as folded. For tests and tools; a search takes its
    /// concepts from the analyzer.
    #[must_use]
    pub fn of_words(words: &str, start: WordStart) -> Self {
        Self {
            concepts: words
                .split_whitespace()
                .map(|word| Concept {
                    word: word.to_string(),
                    forms: vec![word.to_string()],
                    kind: ConceptKind::Word,
                    start,
                })
                .collect(),
            function_words: Vec::new(),
            context: IdentifierContext::default(),
            bm25: Bm25Parameters::FTS5_DEFAULT,
            codes_first: false,
            every_word: false,
        }
    }
}

/// The text of the query stays out of logs (SPEC-0017).
impl fmt::Debug for LexicalQuery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LexicalQuery")
            .field("concepts", &self.concepts)
            .field("function_words", &self.function_words.len())
            .field("context", &self.context)
            .field("bm25", &self.bm25)
            .field("codes_first", &self.codes_first)
            .field("every_word", &self.every_word)
            .finish()
    }
}

/// What a search by text read of the words of a query, kept for the score
/// (SPEC-0006-R76). It holds no read of the store (SPEC-0002-R31): the counts
/// of the search are in memory, so a later commit changes nothing of them.
/// Which passages a file has it asks `reader`, so that is as the reader sees
/// it.
pub trait TextEvidence: Send + Sync {
    /// The counts of `passages` and of `files`, each in the order in which
    /// they are asked. A passage that the search did not match gives `None`,
    /// and a file that the reader does not have gives zeros.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn counts(
        &self,
        passages: &[PassageId],
        files: &[FileId],
        reader: &dyn Hydration,
    ) -> Result<TextCounts, IndexError>;

    /// Every passage of `files` that the search read a word of the query in,
    /// in no order. One statement for all files, not one for each. A backend
    /// without this keeps the default: a result then shows the passage that it
    /// has.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn word_passages(
        &self,
        files: &[FileId],
        reader: &dyn Hydration,
    ) -> Result<Vec<WordPassage>, IndexError> {
        let _ = (files, reader);
        Ok(Vec::new())
    }
}

/// One passage that has a word of a query.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WordPassage {
    pub passage: PassageId,
    pub file: FileId,
    /// Its number in its file.
    pub ordinal: u32,
    /// The places of each concept of the query, in its order.
    pub counts: Vec<u32>,
}

/// The counts of the words of a query in passages and files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextCounts {
    /// Passages of the instance, matched or not.
    pub passages: u64,
    /// Their average length in tokens; 0 without a passage.
    pub average_tokens: f64,
    /// For each concept of the query, in its order, the passages that have one
    /// of its forms; `None` when the search left the word out
    /// (SPEC-0010-R63) or could not ask for it (shorter than the tokenizer
    /// matches, or `Dropped` context).
    pub with: Vec<Option<u64>>,
    /// For each asked passage its length in tokens; `None` when the search did
    /// not match it.
    pub tokens: Vec<Option<u32>>,
    /// The places of each concept in each asked passage: row by row,
    /// `with.len()` numbers each.
    pub in_passages: Vec<u32>,
    /// For each asked file the number of its passages in the chunking that the
    /// instance indexes; 0 for a file without text.
    pub file_passages: Vec<u32>,
    /// The places of each concept in all passages of each asked file, row by
    /// row like `in_passages`.
    pub in_files: Vec<u32>,
}

/// What a lexical search found.
#[derive(Clone, Default)]
pub struct LexicalAnswer {
    /// Best first (SPEC-0006-R21).
    pub passages: Vec<Scored<PassageId>>,
    /// For each concept of the query, in its order, whether its start was
    /// searched (SPEC-0006-R74).
    pub by_start: Vec<bool>,
    /// The counts of the words, when the backend keeps them (SPEC-0006-R76).
    pub evidence: Option<Arc<dyn TextEvidence>>,
}

/// Only how much there is, never the counts (SPEC-0017).
impl fmt::Debug for LexicalAnswer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LexicalAnswer")
            .field("passages", &self.passages.len())
            .field("by_start", &self.by_start)
            .field("evidence", &self.evidence.is_some())
            .finish()
    }
}

/// A strict Boolean/phrase predicate over indexed documents (ADR-0055, SPEC-0010-R59).
///
/// Terms match whole case- and diacritic-folded tokens at document scope;
/// phrases match contiguous folded token sequences within a passage.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "op")]
pub enum BooleanExpr {
    /// Whole folded token present in at least one passage of the document.
    Term {
        /// Folded token; never logged.
        term: String,
    },
    /// Contiguous sequence of folded tokens present in at least one passage.
    Phrase {
        /// Folded tokens in order; never logged.
        terms: Vec<String>,
    },
    /// Every child expression must hold for the document.
    And {
        /// Child predicates.
        children: Vec<BooleanExpr>,
    },
    /// At least one child expression must hold for the document.
    Or {
        /// Child predicates.
        children: Vec<BooleanExpr>,
    },
    /// The inner expression must not hold for any passage of the document.
    Not {
        /// Excluded predicate.
        inner: Box<BooleanExpr>,
    },
}

/// Scoring mode of the `sql-filename` backend (SPEC-0006-R23, R57; ADR-0083).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilenameScoring {
    /// As-built matcher: R45-folded substring match ordered by
    /// `modified DESC, title, id`.
    #[default]
    Substring,
    /// Token-boundary, IDF-weighted title and `rel_path` scorer (SPEC-0006-R57).
    Scored,
}

impl FilenameScoring {
    /// Whether this is the as-built `Substring` mode.
    #[must_use]
    pub const fn is_substring(&self) -> bool {
        matches!(self, Self::Substring)
    }
}

/// A filename/path query (SPEC-0006 section 4.4).
#[derive(Clone, PartialEq, Eq)]
pub struct FilenameQuery {
    /// The text of the query. The `substring` mode matches it. The `scored`
    /// mode reads it only for the bonus of an equal stem and of an equal
    /// extension.
    pub text: String,
    /// The words of the query with their forms (SPEC-0010-R78). The `scored`
    /// mode matches these and splits no text.
    pub concepts: Vec<crate::Concept>,
    /// Scoring mode for `sql-filename` (SPEC-0006-R23, R57; ADR-0083).
    /// External challengers ignore this field.
    pub scoring: FilenameScoring,
    /// The score of SPEC-0010-R85 orders the results: the cut at the depth
    /// takes the files whose name or folders have more codes of the query
    /// first (R88), then by the order of the names.
    pub codes_first: bool,
}

impl FilenameQuery {
    /// Build a filename query with the as-built [`FilenameScoring::Substring`] mode.
    #[must_use]
    pub fn substring(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            concepts: Vec::new(),
            scoring: FilenameScoring::Substring,
            codes_first: false,
        }
    }

    /// A [`FilenameScoring::Scored`] query of plain words, for tests and tools:
    /// each word, which holds no sign, is one concept with no other form. The
    /// analyzer of `seeky-search` reads the query of a person.
    #[must_use]
    pub fn scored(words: impl Into<String>) -> Self {
        let text = words.into();
        let concepts = text
            .split_whitespace()
            .map(|word| {
                let form = crate::fold(word);
                let start =
                    if form.chars().nth(1).is_some() && form.chars().any(char::is_alphabetic) {
                        crate::WordStart::WhenAlone
                    } else {
                        crate::WordStart::Never
                    };
                crate::Concept {
                    word: word.to_owned(),
                    forms: vec![form],
                    kind: crate::ConceptKind::Word,
                    start,
                }
            })
            .collect();
        Self {
            text,
            concepts,
            scoring: FilenameScoring::Scored,
            codes_first: false,
        }
    }
}

/// The text of the query stays out of logs (SPEC-0017).
impl fmt::Debug for FilenameQuery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FilenameQuery")
            .field("text_len", &self.text.len())
            .field("concepts", &self.concepts)
            .field("scoring", &self.scoring)
            .field("codes_first", &self.codes_first)
            .finish()
    }
}

/// A query vector with the space it belongs to (SPEC-0006 section 5.4).
#[derive(Clone, Copy, Debug)]
pub struct QueryVector<'a> {
    /// Space key of the embedder that produced the vector.
    pub space_key: &'a str,
    /// Query values; the instance validates length and finiteness.
    pub values: &'a [f32],
}

/// BM25 `k1` and `b` carried to a lexical backend with the query
/// (SPEC-0010-R34, WP-4.6).
///
/// The values are configuration, per analyzer family, and never a backend
/// default: a backend that cannot honor a non-default pair fails with
/// [`IndexError::Backend`] instead of silently substituting its own constants.
/// The query-time carrier is the reversible choice — it changes no stored data
/// and starts no generation rebuild — while the same values recorded in a
/// generation build key would turn every tuning point into a new index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bm25Parameters {
    /// Term-frequency saturation (`k1`); `0.0` disables saturation.
    pub k1: f64,
    /// Length-normalization weight (`b`) in `[0, 1]`; `0.0` ignores length.
    pub b: f64,
}

impl Bm25Parameters {
    /// The FTS5 built-in scorer's constants, the as-built behavior.
    pub const FTS5_DEFAULT: Self = Self { k1: 1.2, b: 0.75 };

    /// Whether this pair is the backend's as-built default.
    #[must_use]
    pub fn is_default(self) -> bool {
        self == Self::FTS5_DEFAULT
    }

    /// Validate the documented range: finite `k1 >= 0` and `b` in `[0, 1]`.
    ///
    /// # Errors
    ///
    /// [`IndexError::InvalidBm25Parameters`] for a negative, non-finite, or
    /// out-of-range value.
    pub fn validate(self) -> Result<Self, IndexError> {
        if !self.k1.is_finite() || self.k1 < 0.0 {
            return Err(IndexError::InvalidBm25Parameters);
        }
        if !self.b.is_finite() || !(0.0..=1.0).contains(&self.b) {
            return Err(IndexError::InvalidBm25Parameters);
        }
        Ok(self)
    }
}

/// Lexical (BM25) retrieval (SPEC-0006-R20).
pub trait LexicalIndex: Send + Sync {
    /// Identity and capabilities of this instance.
    fn descriptor(&self) -> &BackendDescriptor;

    /// At most `limit` passages, best first (SPEC-0006-R21), scored with the
    /// `k1` and `b` of the query. A backend that cannot honor the pair returns
    /// a typed error and never uses other values (SPEC-0010-R34).
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6 and
    /// [`IndexError::InvalidBm25Parameters`].
    fn search(
        &self,
        query: &LexicalQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<LexicalAnswer, IndexError>;

    /// Resolve the exact set of documents matching a strict Boolean/phrase
    /// predicate at document scope (ADR-0055, SPEC-0010-R61).
    ///
    /// Returns `Ok(None)` when the backend does not implement native document
    /// set resolution; the ranking pipeline then enforces the predicate as a
    /// post-filter over hydrated candidates.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn matching_files(
        &self,
        _expr: &BooleanExpr,
        _filter: UnitFilter<'_>,
    ) -> Result<Option<FileSet>, IndexError> {
        Ok(None)
    }
}

/// Filename/path retrieval over files (SPEC-0006-R20).
///
/// A file hit is mapped to its ordinal-0 passage by the caller so the fused
/// ranking stays in one unit space (SPEC-0006-R23).
pub trait FilenameIndex: Send + Sync {
    /// Identity and capabilities of this instance.
    fn descriptor(&self) -> &BackendDescriptor;

    /// At most `limit` files, best first (SPEC-0006-R21), with what the search
    /// read of the names when the backend can give it (R75).
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn search(
        &self,
        query: &FilenameQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<NameAnswer, IndexError>;
}

/// Dense retrieval inside exactly one embedding space (SPEC-0006-R20, R27).
pub trait VectorIndex: Send + Sync {
    /// Identity and capabilities of this instance.
    fn descriptor(&self) -> &BackendDescriptor;

    /// The recorded space: dimension, encoding, metric, modality, space key.
    fn space(&self) -> &VectorSpace;

    /// At most `limit` units, best first (SPEC-0006-R21).
    ///
    /// # Errors
    ///
    /// `DimensionMismatch`, `NonFiniteVector`, `SpaceMismatch`, or another
    /// typed failure of SPEC-0006 section 4.6.
    fn search(
        &self,
        query: &QueryVector<'_>,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<UnitRef>>, IndexError>;

    /// For each of `units`, whether the instance has its vector, in their order
    /// and asked once for all of them (SPEC-0010-R86). `None` when the backend
    /// cannot say; the score then takes it that a passage has one.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn has_vectors(&self, units: &[UnitRef]) -> Result<Option<Vec<bool>>, IndexError> {
        let _ = units;
        Ok(None)
    }
}

/// One prepared passage change (writer side, SPEC-0006 section 4.4).
#[derive(Clone, Copy, Debug)]
pub enum PassageChange<'a> {
    /// Insert or replace a passage.
    Upsert {
        /// Passage identifier.
        id: PassageId,
        /// Owning file.
        file: FileId,
        /// Passage text.
        text: &'a str,
    },
    /// Remove a passage.
    Delete {
        /// Passage identifier.
        id: PassageId,
    },
}

/// One prepared file change (filename writer side).
#[derive(Clone, Copy, Debug)]
pub enum FileChange<'a> {
    /// Insert or replace a file.
    Upsert {
        /// File identifier.
        id: FileId,
        /// Display title.
        title: &'a str,
        /// Root-relative path.
        rel_path: &'a str,
    },
    /// Remove a file.
    Delete {
        /// File identifier.
        id: FileId,
    },
}

/// One prepared vector change (vector writer side).
#[derive(Clone, Copy, Debug)]
pub enum VectorChange<'a> {
    /// Insert or replace a unit vector.
    Upsert {
        /// Retrieval unit.
        unit: UnitRef,
        /// Owning file, so an external backend can apply a file filter during
        /// its scan (SPEC-0006-R22).
        file: FileId,
        /// Space the vector belongs to.
        space_key: &'a str,
        /// Parity group of the producing variant.
        parity_group: &'a str,
        /// Vector values.
        values: &'a [f32],
    },
    /// Remove a unit vector.
    Delete {
        /// Retrieval unit.
        unit: UnitRef,
    },
}

/// Writer side of a lexical index; owned by the store-writer actor (R7).
pub trait LexicalIndexWriter: Send {
    /// Apply prepared changes.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn apply(&mut self, changes: &[PassageChange<'_>]) -> Result<(), IndexError>;

    /// Make the applied changes durable and record `applied_through`.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn commit(&mut self, through: ChangeSeq) -> Result<(), IndexError>;

    /// Highest change the instance has applied.
    fn applied_through(&self) -> ChangeSeq;
}

/// Writer side of a filename index; owned by the store-writer actor (R7).
pub trait FilenameIndexWriter: Send {
    /// Apply prepared changes.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn apply(&mut self, changes: &[FileChange<'_>]) -> Result<(), IndexError>;

    /// Make the applied changes durable and record `applied_through`.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn commit(&mut self, through: ChangeSeq) -> Result<(), IndexError>;

    /// Highest change the instance has applied.
    fn applied_through(&self) -> ChangeSeq;
}

/// Writer side of a vector index; owned by the store-writer actor (R7).
pub trait VectorIndexWriter: Send {
    /// Apply prepared changes.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn apply(&mut self, changes: &[VectorChange<'_>]) -> Result<(), IndexError>;

    /// Make the applied changes durable and record `applied_through`.
    ///
    /// # Errors
    ///
    /// The typed index failures of SPEC-0006 section 4.6.
    fn commit(&mut self, through: ChangeSeq) -> Result<(), IndexError>;

    /// Highest change the instance has applied.
    fn applied_through(&self) -> ChangeSeq;
}

/// Where a unit stands in the index (SPEC-0010-R84, R89).
#[derive(Clone, Eq, PartialEq)]
pub struct UnitPlace {
    /// The unit.
    pub unit: UnitRef,
    /// Its file.
    pub file: FileId,
    /// The number of the passage in its file; 0 for a file without text.
    pub ordinal: u32,
    /// The path below the root, with `/`.
    pub rel_path: String,
}

/// The path stays out of logs (SPEC-0017).
impl fmt::Debug for UnitPlace {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UnitPlace")
            .field("unit", &self.unit)
            .field("file", &self.file)
            .field("ordinal", &self.ordinal)
            .finish_non_exhaustive()
    }
}

/// Hydration seam the search pipeline uses after first-stage retrieval
/// (SPEC-0006 section 4.5, R11).
///
/// This is not first-stage retrieval: the store implements it for a read
/// snapshot so the search crate never sees SQL or a `rusqlite` type (R20).
pub trait Hydration {
    /// Where each of `units` stands: its file, for a passage its ordinal, and
    /// the path below the root. One statement for passages and one for files,
    /// not one for each unit. A unit that the snapshot does not have is left
    /// out. A store without this keeps the default: the score then has no
    /// counts of names and of whole files.
    ///
    /// # Errors
    ///
    /// Typed store failures.
    fn places(&self, units: &[UnitRef]) -> Result<Vec<UnitPlace>, StoreError> {
        let _ = units;
        Ok(Vec::new())
    }

    /// The passages of `files` in the chunking that the index instance
    /// `instance` holds, each with its file, in no order and in one statement
    /// (SPEC-0006-R76). With very many files the answer can also have passages
    /// of other files. A store without this keeps the default: the score then
    /// has no counts of whole files.
    ///
    /// # Errors
    ///
    /// Typed store failures.
    fn file_passages(
        &self,
        files: &FileSet,
        instance: i64,
    ) -> Result<Vec<(PassageId, FileId)>, StoreError> {
        let _ = (files, instance);
        Ok(Vec::new())
    }

    /// [`Self::file_passages`], each also with its number in its file. It is a
    /// read of its own because the numbers are not in the index of the files.
    ///
    /// # Errors
    ///
    /// Typed store failures.
    fn numbered_file_passages(
        &self,
        files: &FileSet,
        instance: i64,
    ) -> Result<Vec<(PassageId, FileId, u32)>, StoreError> {
        let _ = (files, instance);
        Ok(Vec::new())
    }

    /// Passage contexts in input order; units absent from the snapshot are
    /// dropped (R11).
    ///
    /// # Errors
    ///
    /// Typed store failures; malformed rows report `Corrupt`.
    fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError>;

    /// The context of each file as a unit of its own ([`UnitRef::File`]), in
    /// input order: its record and its coverage, with no text, page, offsets,
    /// or locator. Files absent from the snapshot are dropped.
    ///
    /// # Errors
    ///
    /// Typed store failures; malformed rows report `Corrupt`.
    fn hydrate_files(&self, files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError>;

    /// The files that match a filter. The pipeline asks before it searches, so
    /// that a filter typed in the query acts before each retriever cuts its
    /// list (SPEC-0010-R17).
    ///
    /// # Errors
    ///
    /// Typed store failures.
    fn matching_files(&self, filter: &crate::ResolvedFilter) -> Result<FileSet, StoreError>;
}

/// One passage's recorded content digest, the near-duplicate key of
/// SPEC-0010 R31.
///
/// `text_hash` is the index-time `blake3` of the passage text
/// (SPEC-0007 §5.5); `None` means the index records none (an index built
/// before WP-3.2), which the pipeline treats as unique and counts (R30).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PassageDigest {
    /// Passage the digest belongs to.
    pub passage: PassageId,
    /// Recorded content hash.
    pub text_hash: Option<[u8; 32]>,
}

/// One document's recorded near-duplicate identity (SPEC-0010 R28–R30).
///
/// `content_hash` and `simhash` are the index-time values of SPEC-0007 §5.5;
/// `ext`, `size`, `modified_ns`, and `rel_path` are the guards and tie-breaks
/// of R28/R29. `version_group` and `duplicate_cluster` carry the evaluation
/// corpus's labels (SPEC-0004); the store records none, so they stay `None`
/// until a labeled corpus supplies them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentDigest {
    /// Public opaque document identifier.
    pub doc_id: String,
    /// `blake3` of the committed document content.
    pub content_hash: Option<[u8; 32]>,
    /// 64-bit SimHash of the document's word tokens.
    pub simhash: Option<u64>,
    /// Lowercase extension without a leading dot.
    pub ext: String,
    /// Indexed size in bytes.
    pub size: i64,
    /// Indexed modified time in UTC nanoseconds.
    pub modified_ns: i64,
    /// Root-relative path with `/` separators.
    pub rel_path: String,
    /// Labeled version group, when an evaluation corpus supplied one.
    pub version_group: Option<String>,
    /// Labeled duplicate cluster, when an evaluation corpus supplied one.
    pub duplicate_cluster: Option<String>,
}

/// How many of the other copies of a result are named (SPEC-0002-R73).
pub const COPIES_NAMED: usize = 20;

/// The files with one identity (SPEC-0006-R71) that a question about some units
/// reached (SPEC-0010-R76).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyGroup {
    /// Each asked unit of these files with the unit of the shown file that
    /// stands for it: `None` when the shown file has no equal passage.
    pub units: Vec<(UnitRef, Option<UnitRef>)>,
    /// How many files of the asked units are not the shown one.
    pub joined: usize,
    /// How many files other than the shown one the request may return.
    pub others: usize,
    /// The first [`COPIES_NAMED`] of them, the best first.
    pub named: Vec<FileId>,
}

/// The order of two root-relative paths by their quality (SPEC-0010-R28): fewer
/// components, then fewer bytes, then byte-wise.
#[must_use]
pub fn path_quality_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    let components = |path: &str| path.split('/').filter(|part| !part.is_empty()).count();
    components(left)
        .cmp(&components(right))
        .then_with(|| left.len().cmp(&right.len()))
        .then_with(|| left.cmp(right))
}

/// Read-only near-duplicate seam the dedupe stage needs
/// (SPEC-0010 R28–R32, R76).
///
/// Like [`Hydration`], this keeps SQL and `rusqlite` types out of
/// `seeky-search` (SPEC-0006-R20). Every method has an empty default so a
/// snapshot without digests stays a counted no-op instead of a panic (R30);
/// the pipeline compares what it asked for with what it received.
pub trait DedupeHydration {
    /// Recorded passage digests in input order; passages absent from the
    /// snapshot are dropped.
    ///
    /// # Errors
    ///
    /// Typed store failures; malformed rows report `Corrupt`.
    fn passage_digests(&self, passages: &[PassageId]) -> Result<Vec<PassageDigest>, StoreError> {
        let _ = passages;
        Ok(Vec::new())
    }

    /// Recorded document identities in input order; documents absent from the
    /// snapshot are dropped.
    ///
    /// # Errors
    ///
    /// Typed store failures; malformed rows report `Corrupt`.
    fn document_digests(&self, documents: &[String]) -> Result<Vec<DocumentDigest>, StoreError> {
        let _ = documents;
        Ok(Vec::new())
    }

    /// The copies among the files of `units` (SPEC-0010-R76).
    ///
    /// `units` are those of the lists of a pass, the best placed first.
    /// `names` is the query as the filename index gets it, and `files` the set
    /// that the request may return (`None` is every file). A file that has no
    /// other file with its identity is in no group.
    ///
    /// # Errors
    ///
    /// Typed store failures; malformed rows report `Corrupt`.
    fn copy_groups(
        &self,
        names: &FilenameQuery,
        units: &[UnitRef],
        files: Option<&FileSet>,
    ) -> Result<Vec<CopyGroup>, StoreError> {
        let _ = (names, units, files);
        Ok(Vec::new())
    }

    /// Distinct-document frequencies of the supplied passage content hashes.
    ///
    /// A hash absent from the result occurs in no recorded document, so its
    /// frequency is zero. The grouped query reads `passages.text_hash` only;
    /// SPEC-0010 §7 Q2 forbids a new column.
    ///
    /// # Errors
    ///
    /// Typed store failures; malformed rows report `Corrupt`.
    fn passage_document_frequencies(
        &self,
        hashes: &[[u8; 32]],
    ) -> Result<Vec<([u8; 32], u32)>, StoreError> {
        let _ = hashes;
        Ok(Vec::new())
    }

    /// Passage vectors of the active text generation, in input order; a
    /// passage whose vector the snapshot cannot hydrate is absent (R31).
    ///
    /// # Errors
    ///
    /// Typed store failures; malformed rows report `Corrupt`.
    fn passage_vectors(
        &self,
        passages: &[PassageId],
    ) -> Result<Vec<(PassageId, Vec<f32>)>, StoreError> {
        let _ = passages;
        Ok(Vec::new())
    }
}

/// Which store component a corruption report refers to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreComponent {
    /// The SQLite database file.
    Database,
    /// A derived index instance or its `GENERATION.json`.
    Index,
    /// The embedding cache.
    Cache,
    /// The write-ahead log.
    Wal,
}

/// Entity a typed `NotFound` refers to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    /// A registered root.
    Root,
    /// A file row.
    File,
    /// A passage row.
    Passage,
    /// A generation row.
    Generation,
    /// An index-instance row.
    Instance,
    /// A settings row.
    Setting,
}

/// Lifecycle state of an index generation (SPEC-0006 section 5.3).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerationState {
    /// Being built; never served.
    Building,
    /// Serving queries.
    Active,
    /// Superseded; collected once no snapshot references it.
    Retired,
    /// Abandoned before promotion.
    Abandoned,
    /// Rows and files removed.
    Collected,
}

impl GenerationState {
    /// Store representation used by the `generations.state` column.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Building => "building",
            Self::Active => "active",
            Self::Retired => "retired",
            Self::Abandoned => "abandoned",
            Self::Collected => "collected",
        }
    }

    /// Parse the store representation.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "building" => Some(Self::Building),
            "active" => Some(Self::Active),
            "retired" => Some(Self::Retired),
            "abandoned" => Some(Self::Abandoned),
            "collected" => Some(Self::Collected),
            _ => None,
        }
    }
}

/// Why a retriever in a generation snapshot cannot serve.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnavailableReason {
    /// The instance rows or files are gone.
    Missing,
    /// SQLite or the instance files fail validation.
    Corrupt,
    /// `applied_through` is ahead of the database commit sequence.
    AheadOfDatabase,
    /// A `GENERATION.json` checksum does not match its files.
    ChecksumMismatch,
    /// The engine is rebuilding the instance.
    Rebuilding,
}

/// Why a generation operation conflicts with the current state.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerationConflict {
    /// The channel already has an active generation when one was required to be absent.
    ChannelActive(ChannelId),
    /// The referenced generation is not building.
    NotBuilding(GenerationId),
    /// The generation is not the active one of its channel.
    NotActive(GenerationId),
    /// The generation still has changes to catch up on.
    NotCaughtUp(GenerationId),
    /// The generation covers fewer units than the active one.
    BelowCoverage(GenerationId),
    /// No generation exists for the channel.
    NoActive(ChannelId),
    /// A recipe declares a component its channel may not own (R26).
    ComponentNotAllowed {
        /// Channel whose recipe is rejected.
        channel: ChannelId,
        /// Component kind that is not allowed there.
        component: IndexKind,
    },
    /// A recipe omits a component its channel must own (R26).
    ComponentRequired {
        /// Channel whose recipe is rejected.
        channel: ChannelId,
        /// Component kind that is required there.
        component: IndexKind,
    },
}

/// A backend selection with its canonical configuration.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackendChoice {
    /// Backend name (`fts5`, `sql-filename`, `exact-f32`).
    pub backend: String,
    /// Backend version; a bump invalidates build keys.
    pub backend_version: u32,
    /// Canonical JSON configuration ("analyzer inside" for lexical).
    pub config: String,
}

/// One vector component of a generation.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VectorChoice {
    /// Modality this component embeds.
    pub modality: Modality,
    /// Vector backend selection.
    pub backend: BackendChoice,
    /// Element encoding (`f32le` as built).
    pub encoding: String,
    /// Similarity metric of the space.
    pub metric: Metric,
}

/// Canonical generation recipe (SPEC-0006 section 4.3).
///
/// [`Self::space`] is `None` for a lexical-only text generation. A change to
/// any element creates a new generation and never mutates an existing one
/// (SPEC-0006-R31).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationRecipe {
    /// Recipe format version; 1.
    pub format: u16,
    /// Owning channel; `text` always exists.
    pub channel: ChannelId,
    /// Embedding-space elements; `None` for a lexical-only generation.
    pub space: Option<SpaceRecipe>,
    /// Chunking key (text channel only).
    pub chunking_key: Option<String>,
    /// Lexical backend (text channel only).
    pub lexical: Option<BackendChoice>,
    /// Filename backend (text channel only).
    pub filename: Option<BackendChoice>,
    /// One vector choice per modality the channel embeds.
    pub vectors: Vec<VectorChoice>,
}

impl GenerationRecipe {
    /// Recipe format this build understands.
    pub const FORMAT: u16 = 1;
}

/// Failures of one index backend (SPEC-0006 section 4.6).
///
/// Every variant carries only an identifier, kind, count, or code: never
/// document text, a file name, or a path (SPEC-0006-R13).
#[derive(Clone, Debug, thiserror::Error)]
pub enum IndexError {
    /// A vector has another length than the instance records.
    #[error("vector dimension mismatch: expected {expected}, got {got}")]
    DimensionMismatch {
        /// Recorded dimension of the instance's space.
        expected: u32,
        /// Length of the rejected vector.
        got: u32,
    },
    /// A vector contains NaN or an infinity.
    #[error("vector contains a non-finite value")]
    NonFiniteVector,
    /// The vector belongs to another embedding space or parity group.
    #[error("embedding space mismatch")]
    SpaceMismatch,
    /// The instance's bytes fail validation.
    #[error("index component {kind:?} is corrupt")]
    Corrupt {
        /// Affected component kind.
        kind: IndexKind,
    },
    /// The component cannot serve.
    #[error("index component {kind:?} is unavailable")]
    Unavailable {
        /// Affected component kind.
        kind: IndexKind,
    },
    /// The volume is full.
    #[error("disk full")]
    DiskFull,
    /// An I/O failure, reduced to its kind (never its path).
    #[error("index I/O error: {0:?}")]
    Io(std::io::ErrorKind),
    /// A backend-reported failure code.
    #[error("backend {backend} error code {code}")]
    Backend {
        /// Backend name.
        backend: &'static str,
        /// Backend-specific error code.
        code: i32,
    },
    /// BM25 `k1`/`b` are outside their documented range, or the backend cannot
    /// honor an explicit pair for this query form (SPEC-0010-R34).
    #[error("BM25 parameters are invalid or unsupported for this query")]
    InvalidBm25Parameters,
}

/// Failures of the store (SPEC-0006 section 4.6).
///
/// There is deliberately no free-text catch-all variant; SQL text, bound
/// parameters, and paths never enter an error (SPEC-0006-R12, R13).
#[derive(Clone, Debug, thiserror::Error)]
pub enum StoreError {
    /// The database schema is newer than this binary supports.
    #[error("database schema {found} is newer than supported {supported}")]
    SchemaTooNew {
        /// Version found in `PRAGMA user_version`.
        found: u32,
        /// Newest version this binary understands.
        supported: u32,
    },
    /// The database is non-empty but matches no known schema fingerprint.
    #[error("database schema not recognized")]
    UnrecognizedSchema,
    /// A forward migration step failed and was rolled back.
    #[error("migration from {from} to {to} failed")]
    MigrationFailed {
        /// Version before the failed step.
        from: u32,
        /// Version the step targeted.
        to: u32,
    },
    /// A store component fails its integrity checks.
    #[error("{component:?} is corrupt")]
    Corrupt {
        /// Affected component.
        component: StoreComponent,
    },
    /// The volume is full.
    #[error("disk full")]
    DiskFull,
    /// A pre-flight estimate does not fit the free space.
    #[error("insufficient disk: need {needed} bytes, {available} available")]
    InsufficientDisk {
        /// Estimated bytes required.
        needed: u64,
        /// Bytes currently free.
        available: u64,
    },
    /// The writer thread has stopped.
    #[error("writer stopped")]
    WriterClosed,
    /// Writes are paused after a full-disk failure.
    #[error("writes paused")]
    WritesPaused,
    /// A generation operation conflicts with the current state.
    #[error("generation conflict: {0:?}")]
    GenerationConflict(GenerationConflict),
    /// A referenced row does not exist.
    #[error("not found: {0:?}")]
    NotFound(EntityKind),
    /// A commit named a job that a removal or another owner already finished.
    #[error("job is no longer pending")]
    StaleJob,
    /// A SQLite failure, reduced to its extended result code.
    #[error("sqlite error code {0}")]
    Sqlite(i32),
    /// An I/O failure, reduced to its kind (never its path).
    #[error("io error: {0:?}")]
    Io(std::io::ErrorKind),
    /// An index backend failure.
    #[error(transparent)]
    Index(IndexError),
}

impl From<IndexError> for StoreError {
    fn from(error: IndexError) -> Self {
        Self::Index(error)
    }
}

/// Typed store events published to `Store::subscribe` listeners.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "event")]
pub enum StorageEvent {
    /// A transaction failed because the volume is full; writes are paused.
    DiskFull,
    /// Free space fell below `store.disk.min_free_bytes`.
    LowDisk {
        /// Bytes currently free.
        available: u64,
    },
    /// An instance failed validation and will be rebuilt.
    InstanceInvalid {
        /// Owning generation.
        generation: GenerationId,
        /// Affected component kind.
        kind: IndexKind,
    },
    /// A generation changed lifecycle state.
    GenerationStateChanged {
        /// Owning channel.
        channel: ChannelId,
        /// Affected generation.
        generation: GenerationId,
        /// New state.
        state: GenerationState,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filename_query_shows_no_text() {
        let query = FilenameQuery::scored("contrato 2024");
        let shown = format!("{query:?}");
        assert!(!shown.contains("contrato"), "{shown}");
        assert!(!shown.contains("2024"), "{shown}");
    }

    #[test]
    fn change_seq_advances_and_saturates() {
        assert_eq!(ChangeSeq(0).next(), ChangeSeq(1));
        assert_eq!(ChangeSeq(u64::MAX).next(), ChangeSeq(u64::MAX));
    }

    #[test]
    fn generation_state_round_trips_through_its_column_form() {
        for state in [
            GenerationState::Building,
            GenerationState::Active,
            GenerationState::Retired,
            GenerationState::Abandoned,
            GenerationState::Collected,
        ] {
            assert_eq!(GenerationState::parse(state.as_str()), Some(state));
        }
        assert_eq!(GenerationState::parse("other"), None);
    }

    #[test]
    fn store_errors_debug_and_display_carry_no_free_text() {
        // SPEC-0006-R13: every variant is constructible from identifiers only.
        let errors = [
            StoreError::SchemaTooNew {
                found: 3,
                supported: 2,
            },
            StoreError::UnrecognizedSchema,
            StoreError::MigrationFailed { from: 1, to: 2 },
            StoreError::Corrupt {
                component: StoreComponent::Database,
            },
            StoreError::DiskFull,
            StoreError::InsufficientDisk {
                needed: 10,
                available: 1,
            },
            StoreError::WriterClosed,
            StoreError::WritesPaused,
            StoreError::GenerationConflict(GenerationConflict::NotActive(GenerationId(7))),
            StoreError::NotFound(EntityKind::File),
            StoreError::Sqlite(11),
            StoreError::Io(std::io::ErrorKind::UnexpectedEof),
            StoreError::Index(IndexError::DimensionMismatch {
                expected: 4,
                got: 5,
            }),
        ];
        for error in errors {
            let rendered = format!("{error} {error:?}");
            assert!(!rendered.is_empty());
        }
    }

    #[test]
    fn generation_recipe_requires_the_spec0006_shape() {
        // SPEC-0006 section 4.3: the recipe is versioned and channel-scoped.
        let recipe = GenerationRecipe {
            format: GenerationRecipe::FORMAT,
            channel: ChannelId::text(),
            space: None,
            chunking_key: Some("poc-v1".into()),
            lexical: Some(BackendChoice {
                backend: "fts5".into(),
                backend_version: 1,
                config: "{}".into(),
            }),
            filename: None,
            vectors: Vec::new(),
        };
        assert_eq!(recipe.format, 1);
        assert_eq!(recipe.channel, ChannelId::text());
        assert!(recipe.space.is_none());
    }

    /// A minimal backend that proves the section 4.4 traits are implementable
    /// with `seeky-core` types alone (SPEC-0006-R20).
    struct FakeLexical {
        descriptor: BackendDescriptor,
    }

    impl LexicalIndex for FakeLexical {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            _query: &LexicalQuery,
            filter: UnitFilter<'_>,
            limit: usize,
        ) -> Result<LexicalAnswer, IndexError> {
            let allowed = match filter {
                UnitFilter::All => Vec::new(),
                UnitFilter::Files(files) => files.ids().to_vec(),
            };
            let passages = allowed
                .iter()
                .take(limit)
                .enumerate()
                .map(|(index, file)| Scored {
                    unit: PassageId(file.0),
                    score: 1.0 / (index as f32 + 1.0),
                })
                .collect();
            Ok(LexicalAnswer {
                passages,
                by_start: Vec::new(),
                evidence: None,
            })
        }
    }

    #[test]
    fn index_traits_are_implementable_with_core_types() {
        // SPEC-0006-R20: a backend needs no store or SQL type to serve.
        let backend = FakeLexical {
            descriptor: BackendDescriptor {
                kind: IndexKind::Lexical,
                backend: "fake",
                backend_version: 1,
                build_key: "bk".into(),
                supports_pushdown: true,
            },
        };
        let files = FileSet::new(vec![FileId(3), FileId(1), FileId(3)]);
        assert_eq!(files.ids(), [FileId(1), FileId(3)]);
        let query = LexicalQuery::of_words("x", WordStart::Never);
        let hits = backend
            .search(&query, UnitFilter::Files(&files), 10)
            .expect("search")
            .passages;
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].unit, PassageId(1));
        assert!(hits.windows(2).all(|pair| pair[0].score >= pair[1].score));
        assert_eq!(backend.descriptor().kind, IndexKind::Lexical);
    }

    // SPEC-0010-R34: a bad pair is never clamped.
    #[test]
    fn out_of_range_parameters_are_rejected() {
        for (k1, b) in [
            (-0.1, 0.75),
            (f64::NAN, 0.75),
            (1.2, -0.1),
            (1.2, 1.1),
            (1.2, f64::INFINITY),
        ] {
            let parameters = Bm25Parameters { k1, b };
            assert!(parameters.validate().is_err(), "{parameters:?}");
        }
        assert!(Bm25Parameters::FTS5_DEFAULT.validate().is_ok());
    }

    // SPEC-0017: the evidence holds the counts of files.
    #[test]
    fn debug_of_a_lexical_answer_says_only_how_much_there_is() {
        let answer = LexicalAnswer {
            passages: vec![Scored {
                unit: PassageId(7041),
                score: 1.5,
            }],
            by_start: vec![true],
            evidence: None,
        };
        assert_eq!(
            format!("{answer:?}"),
            "LexicalAnswer { passages: 1, by_start: [true], evidence: false }"
        );
    }

    #[test]
    fn debug_of_a_lexical_query_prints_no_text() {
        // SPEC-0017.
        let mut query = LexicalQuery::of_words("contrato", WordStart::Typing);
        query.function_words = vec!["sobre".into()];
        let shown = format!("{query:?}");
        assert!(!shown.contains("contrato"), "{shown}");
        assert!(!shown.contains("sobre"), "{shown}");
    }

    #[test]
    fn vector_space_carries_its_recorded_dimension() {
        // SPEC-0006-R24: everything comes from the recorded space.
        let space = VectorSpace {
            space_key: "sk".into(),
            parity_group: "pg".into(),
            modality: Modality::Text,
            dimension: 768,
            encoding: "f32le".into(),
            metric: Metric::Dot,
        };
        let query = QueryVector {
            space_key: "sk",
            values: &[0.0; 768],
        };
        assert_eq!(
            usize::try_from(space.dimension).unwrap_or(0),
            query.values.len()
        );
        assert_eq!(space.modality, Modality::Text);
        assert_eq!(space.metric, Metric::Dot);
    }

    // SPEC-0006-R25: a retrieval unit knows its modality.
    #[test]
    fn unit_ref_reports_its_modality() {
        assert_eq!(UnitRef::Passage(PassageId(1)).modality(), Modality::Text);
        assert_eq!(UnitRef::Visual(VisualUnitId(2)).modality(), Modality::Image);
        assert_eq!(UnitRef::Passage(PassageId(1)).id(), 1);
        assert_eq!(UnitRef::Visual(VisualUnitId(2)).id(), 2);
    }

    // ADR-0106: what only a passage has is asked for through this.
    #[test]
    fn only_a_passage_unit_has_a_passage() {
        assert_eq!(UnitRef::Passage(PassageId(7)).passage(), Some(PassageId(7)));
        assert_eq!(UnitRef::Visual(VisualUnitId(7)).passage(), None);
    }

    // SPEC-0006-R25: the visual-unit vocabulary is closed and round-trips.
    #[test]
    fn visual_unit_kind_round_trips() {
        for kind in [
            VisualUnitKind::Image,
            VisualUnitKind::Slide,
            VisualUnitKind::Figure,
            VisualUnitKind::PageRegion,
        ] {
            assert_eq!(VisualUnitKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(VisualUnitKind::parse("video"), None);
    }

    // SPEC-0006-R30: fusion keeps order and discards raw scores.
    #[test]
    fn tagged_ranking_keeps_only_ranks() {
        let tag = RankingTag {
            retriever: RetrieverKind::Dense,
            channel: ChannelId::visual(),
            modality: Modality::Image,
        };
        let first = TaggedRanking::from_scored(
            tag.clone(),
            &[
                Scored {
                    unit: UnitRef::Visual(VisualUnitId(9)),
                    score: 0.9,
                },
                Scored {
                    unit: UnitRef::Visual(VisualUnitId(4)),
                    score: 0.1,
                },
            ],
        );
        let rescaled = TaggedRanking::from_scored(
            tag.clone(),
            &[
                Scored {
                    unit: UnitRef::Visual(VisualUnitId(9)),
                    score: 1.0e6,
                },
                Scored {
                    unit: UnitRef::Visual(VisualUnitId(4)),
                    score: -3.5,
                },
            ],
        );
        assert_eq!(first, rescaled);
        assert_eq!(
            first.units,
            vec![
                UnitRef::Visual(VisualUnitId(9)),
                UnitRef::Visual(VisualUnitId(4))
            ]
        );
        assert_eq!(first.len(), 2);
        assert!(!first.is_empty());
        assert_eq!(first.tag.retriever, RetrieverKind::Dense);
        assert_eq!(first.tag.modality, Modality::Image);
    }

    // SPEC-0006-R25: a visual unit carries its locator, size, and hash.
    #[test]
    fn visual_unit_carries_its_locator_and_size() {
        let unit = VisualUnit {
            id: VisualUnitId(7),
            file: FileId(3),
            ordinal: 1,
            kind: VisualUnitKind::Figure,
            locator: Locator::Region {
                page: 4,
                x: 0,
                y: 8,
                width: 640,
                height: 480,
            },
            width: Some(640),
            height: Some(480),
            content_hash: vec![1, 2, 3],
        };
        assert_eq!(unit.kind, VisualUnitKind::Figure);
        assert!(matches!(
            unit.locator,
            Locator::Region {
                page: 4,
                width: 640,
                ..
            }
        ));
    }
}
