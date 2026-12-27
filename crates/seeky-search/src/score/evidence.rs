//! The counts of the candidates of one pass, read once for all of them
//! (SPEC-0010-R84, §5.9).

use super::{Averages, Counts, Lengths, Rarity};
use crate::RankingError;
use crate::retrieve::{SourceEvidence, Unanswered};
use seeky_core::function_words::is_function_word;
use seeky_core::{
    ChunkContext, Concept, FileId, Hydration, IndexError, PassageId, QueryWords, RetrieverKind,
    UnitPlace, UnitRef, WordPassage,
};
use std::collections::{HashMap, HashSet};

/// The share of the passages that a function word which a limit left out is
/// taken to be in (§5.9).
const FUNCTION_WORD_SHARE: f64 = 0.1;
/// The same for every other word.
const OTHER_WORD_SHARE: f64 = 0.5;

/// What the full text says of the index.
struct TextTotals {
    passages: u64,
    average_tokens: f64,
    with: Vec<Option<u64>>,
}

/// What the names say of the index.
struct NameTotals {
    files: u64,
    files_with_text: u64,
    average_words: f64,
    with: Vec<u64>,
}

struct PassageRow {
    tokens: Option<u32>,
    counts: Vec<u32>,
}

struct FileText {
    passages: u32,
    counts: Vec<u32>,
}

struct FileName {
    words: u32,
    in_name: Vec<u32>,
    in_folders: Vec<u32>,
}

/// The counts of one list, in the order of its candidates.
pub(crate) struct Rows {
    /// One for each concept of the query.
    pub rarity: Vec<Rarity>,
    /// For each candidate one entry for each concept.
    pub counts: Vec<Counts>,
    pub lengths: Vec<Lengths>,
    pub averages: Averages,
}

/// What was read of the candidates of one pass. A candidate is asked for once:
/// a later list asks only for what it adds. All of it is memory: what is read
/// later is read through the reader of the pass, which gives its snapshot back
/// before each list leaves (SPEC-0002-R31).
pub(crate) struct Evidence {
    sources: SourceEvidence,
    asked_units: HashSet<UnitRef>,
    asked_files: HashSet<FileId>,
    places: HashMap<UnitRef, UnitPlace>,
    text: Option<TextTotals>,
    names: Option<NameTotals>,
    passages: HashMap<PassageId, PassageRow>,
    text_files: HashMap<FileId, FileText>,
    name_files: HashMap<FileId, FileName>,
}

impl Evidence {
    pub(crate) fn new(sources: SourceEvidence) -> Self {
        Self {
            sources,
            asked_units: HashSet::new(),
            asked_files: HashSet::new(),
            places: HashMap::new(),
            text: None,
            names: None,
            passages: HashMap::new(),
            text_files: HashMap::new(),
            name_files: HashMap::new(),
        }
    }

    /// Where a unit that was read stands: its file and its place there.
    pub(crate) fn place(&self, unit: UnitRef) -> Option<&UnitPlace> {
        self.places.get(&unit)
    }

    /// Whether the search by text gave its counts.
    pub(crate) fn text_answered(&self) -> bool {
        self.text.is_some()
    }

    /// Whether the search by text left passages with a word unread (R95).
    pub(crate) fn left_unread(&self) -> bool {
        self.sources
            .text
            .as_ref()
            .is_some_and(|text| text.left_unread())
    }

    /// Whether the search by names gave its counts.
    pub(crate) fn names_answered(&self) -> bool {
        self.names.is_some()
    }

    /// The passages of `files` that have a word, read once for all of them.
    pub(crate) fn word_passages(
        &self,
        files: &[FileId],
        hydration: &dyn Hydration,
        unanswered: &mut Unanswered,
    ) -> Result<Vec<WordPassage>, RankingError> {
        let Some(source) = &self.sources.text else {
            return Ok(Vec::new());
        };
        let passages = answered(
            source.word_passages(files, hydration),
            RetrieverKind::Lexical,
            unanswered,
        )?;
        Ok(passages.unwrap_or_default())
    }

    /// Read what is not read yet of `units`. An index that does not answer
    /// here takes its counts away and is noted (R77).
    pub(crate) fn read(
        &mut self,
        units: &[UnitRef],
        hydration: &dyn Hydration,
        unanswered: &mut Unanswered,
    ) -> Result<(), RankingError> {
        let new: Vec<UnitRef> = units
            .iter()
            .copied()
            .filter(|&unit| self.asked_units.insert(unit))
            .collect();
        // Without a candidate the totals are still read once: they say how rare
        // each word is, and so whether any file has it (SPEC-0002-R79).
        if new.is_empty() && (self.text.is_some() || self.names.is_some()) {
            return Ok(());
        }
        for place in hydration.places(&new).map_err(RankingError::Store)? {
            self.places.insert(place.unit, place);
        }
        let passages: Vec<PassageId> = new.iter().filter_map(|unit| unit.passage()).collect();
        let files: Vec<FileId> = new
            .iter()
            .filter_map(|unit| self.places.get(unit))
            .map(|place| place.file)
            .filter(|&file| self.asked_files.insert(file))
            .collect();
        self.read_text(&passages, &files, hydration, unanswered)?;
        self.read_names(&files, unanswered)
    }

    fn read_text(
        &mut self,
        passages: &[PassageId],
        files: &[FileId],
        hydration: &dyn Hydration,
        unanswered: &mut Unanswered,
    ) -> Result<(), RankingError> {
        let Some(source) = &self.sources.text else {
            return Ok(());
        };
        let Some(counts) = answered(
            source.counts(passages, files, hydration),
            RetrieverKind::Lexical,
            unanswered,
        )?
        else {
            self.sources.text = None;
            self.text = None;
            self.passages.clear();
            self.text_files.clear();
            return Ok(());
        };
        let width = counts.with.len();
        for (at, &passage) in passages.iter().enumerate() {
            self.passages.insert(
                passage,
                PassageRow {
                    tokens: counts.tokens.get(at).copied().flatten(),
                    counts: row(&counts.in_passages, at, width),
                },
            );
        }
        for (at, &file) in files.iter().enumerate() {
            self.text_files.insert(
                file,
                FileText {
                    passages: counts.file_passages.get(at).copied().unwrap_or(0),
                    counts: row(&counts.in_files, at, width),
                },
            );
        }
        self.text = Some(TextTotals {
            passages: counts.passages,
            average_tokens: counts.average_tokens,
            with: counts.with,
        });
        Ok(())
    }

    fn read_names(
        &mut self,
        files: &[FileId],
        unanswered: &mut Unanswered,
    ) -> Result<(), RankingError> {
        let Some(source) = &self.sources.names else {
            return Ok(());
        };
        let Some(counts) = answered(source.counts(files), RetrieverKind::Filename, unanswered)?
        else {
            self.sources.names = None;
            self.names = None;
            self.name_files.clear();
            return Ok(());
        };
        let width = counts.with.len();
        for (at, &file) in files.iter().enumerate() {
            self.name_files.insert(
                file,
                FileName {
                    words: counts.words.get(at).copied().unwrap_or(0),
                    in_name: row(&counts.in_names, at, width),
                    in_folders: row(&counts.in_folders, at, width),
                },
            );
        }
        self.names = Some(NameTotals {
            files: counts.files,
            files_with_text: counts.files_with_text,
            average_words: counts.average_words,
            with: counts.with,
        });
        Ok(())
    }

    /// The counts of the candidates `contexts`, which were read. A word that a
    /// limit left out of the search is counted in the text of each candidate by
    /// the matcher of the highlights (`words`), and so is every word in a
    /// passage that a search for common words only did not read (R95).
    pub(crate) fn rows(
        &self,
        contexts: &[&ChunkContext],
        concepts: &[Concept],
        words: &QueryWords,
    ) -> Rows {
        let rarity: Vec<Rarity> = concepts
            .iter()
            .enumerate()
            .map(|(at, concept)| self.rarity(at, concept))
            .collect();
        let left_out: Vec<bool> = rarity
            .iter()
            .map(|rarity| matches!(rarity, Rarity::LeftOut { .. }))
            .collect();
        let any_left_out = left_out.contains(&true);
        let left_unread = self.left_unread();
        let width = concepts.len();
        let mut counts = vec![Counts::default(); contexts.len() * width];
        let mut lengths = Vec::with_capacity(contexts.len());
        // One `Lengths` for each candidate, also for a query without a concept,
        // whose rows are empty: the score counts its candidates by them.
        for (number, context) in contexts.iter().enumerate() {
            let row = &mut counts[number * width..][..width];
            let file = self.places.get(&context.unit).map(|place| place.file);
            let passage = context.unit.passage().and_then(|id| self.passages.get(&id));
            let text = file.and_then(|file| self.text_files.get(&file));
            let name = file.and_then(|file| self.name_files.get(&file));
            let of = |values: Option<&Vec<u32>>, at: usize| {
                values
                    .and_then(|values| values.get(at))
                    .copied()
                    .unwrap_or(0)
            };
            for (at, count) in row.iter_mut().enumerate() {
                *count = Counts {
                    passage: of(passage.map(|row| &row.counts), at),
                    name: of(name.map(|row| &row.in_name), at),
                    folder: of(name.map(|row| &row.in_folders), at),
                    document: of(text.map(|row| &row.counts), at),
                };
            }
            let unread = left_unread && passage.is_none_or(|row| row.tokens.is_none());
            if (any_left_out || unread) && context.unit.passage().is_some() {
                let chars: Vec<char> = context.text.chars().collect();
                words.each(&chars, &mut |concept, _, _| {
                    let counted = left_out
                        .get(concept)
                        .is_some_and(|&left_out| left_out || unread);
                    if counted {
                        row[concept].passage += 1;
                    }
                });
            }
            lengths.push(Lengths {
                passage_tokens: passage.and_then(|row| row.tokens),
                name_words: name.map_or(0, |row| row.words),
                file_passages: text.map_or(0, |row| row.passages),
            });
        }
        Rows {
            rarity,
            counts,
            lengths,
            averages: self.averages(),
        }
    }

    /// §5.9: the passages that have the word, else the files whose name or
    /// folders have it, else none.
    fn rarity(&self, at: usize, concept: &Concept) -> Rarity {
        let by_names = || {
            self.names
                .as_ref()
                .and_then(|names| {
                    let with = names.with.get(at).copied().filter(|&with| with > 0)?;
                    Some(Rarity::Files {
                        with,
                        of: names.files,
                    })
                })
                .unwrap_or(Rarity::Nowhere)
        };
        let Some(text) = &self.text else {
            return by_names();
        };
        match text.with.get(at).copied().flatten() {
            Some(0) => by_names(),
            Some(with) => Rarity::Passages {
                with,
                of: text.passages,
            },
            None => Rarity::LeftOut {
                share: if concept
                    .forms
                    .first()
                    .is_some_and(|word| is_function_word(word))
                {
                    FUNCTION_WORD_SHARE
                } else {
                    OTHER_WORD_SHARE
                },
                of: text.passages,
            },
        }
    }

    fn averages(&self) -> Averages {
        let files_with_text = self.names.as_ref().map_or(0, |names| names.files_with_text);
        Averages {
            passage_tokens: self.text.as_ref().map_or(0.0, |text| text.average_tokens),
            name_words: self.names.as_ref().map_or(0.0, |names| names.average_words),
            file_passages: match &self.text {
                Some(text) if files_with_text > 0 => text.passages as f64 / files_with_text as f64,
                _ => 0.0,
            },
        }
    }
}

/// One row of a table of `width` columns.
fn row(table: &[u32], at: usize, width: usize) -> Vec<u32> {
    table
        .get(at * width..(at + 1) * width)
        .map_or_else(|| vec![0; width], <[u32]>::to_vec)
}

/// The counts of one index, or nothing when it did not answer. A cancelled
/// search stops.
pub(crate) fn answered<T>(
    counts: Result<T, IndexError>,
    retriever: RetrieverKind,
    unanswered: &mut Unanswered,
) -> Result<Option<T>, RankingError> {
    match counts {
        Ok(counts) => Ok(Some(counts)),
        Err(IndexError::Cancelled) => Err(RankingError::Cancelled),
        Err(error) => {
            unanswered.record(retriever, &error.into());
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0006-R78: a stopped count is no retriever that did not answer.
    #[test]
    fn a_cancelled_count_stops_the_search() {
        let mut unanswered = Unanswered::default();
        let made = answered::<()>(
            Err(IndexError::Cancelled),
            RetrieverKind::Dense,
            &mut unanswered,
        );
        assert!(matches!(made, Err(RankingError::Cancelled)), "{made:?}");
        assert!(!unanswered.contains(RetrieverKind::Dense));
    }
}
