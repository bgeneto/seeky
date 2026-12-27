//! Why each result is there (SPEC-0002-R79): a projection of the counts of the
//! score, and the passage that a result shows when only its name found it.
//! Nothing is counted a second time. A passage that is shown in place of
//! another one is the only text that is read for this.

use super::evidence::{Evidence, Rows};
use super::{Rarity, weight};
use crate::RankingError;
use crate::retrieve::{SourceRanking, Unanswered};
use seeky_core::{
    ChunkContext, Concept, FilterMode, FilterReport, HitWhy, HitWord, Hydration, MAX_CONCEPTS,
    QueryAnalysis, QueryWord, QueryWords, Reasons, RetrieverKind, UnitRef, WordPassage,
};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// The words that the file of one candidate has, one bit for each concept.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Has {
    name: u64,
    folder: u64,
    /// Any passage of the file; for a word that is not `whole_text`, the
    /// passage that the result shows.
    text: u64,
}

impl Has {
    fn any(self) -> u64 {
        self.name | self.folder | self.text
    }
}

/// What the results of one scored list say of the words.
#[derive(Clone, Default)]
pub(crate) struct Why {
    /// The concepts whose search covered the whole text.
    whole_text: u64,
    names_answered: bool,
    /// No file of the index has any of the words.
    nowhere: bool,
    /// A candidate that the search may return has one.
    candidate_has_one: bool,
    of: HashMap<UnitRef, Has>,
    /// The passage that a candidate shows in place of its own: it was found by
    /// its name only, and this passage of its file has the words.
    pub shown: HashMap<UnitRef, Arc<ChunkContext>>,
}

/// Only how much there is, never the texts (SPEC-0017).
impl fmt::Debug for Why {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Why")
            .field("candidates", &self.of.len())
            .field("shown", &self.shown.len())
            .finish_non_exhaustive()
    }
}

/// The candidates of one list and what the score has of them.
pub(super) struct Candidates<'a> {
    /// Those that the search may return.
    pub contexts: &'a [&'a ChunkContext],
    /// The counts of `contexts`, in their order.
    pub rows: &'a Rows,
    /// The lists of the retrievers.
    pub rankings: &'a [SourceRanking],
    pub concepts: usize,
    pub words: &'a QueryWords,
}

impl Why {
    /// Project the counts, and choose the passages of the files that only
    /// their names found.
    ///
    /// # Errors
    ///
    /// A failed read of the chosen passages.
    pub(super) fn read(
        candidates: &Candidates<'_>,
        evidence: &Evidence,
        hydration: &dyn Hydration,
        unanswered: &mut Unanswered,
    ) -> Result<Self, RankingError> {
        let Candidates {
            contexts,
            rows,
            rankings,
            concepts,
            words,
        } = *candidates;
        let text_answered = evidence.text_answered();
        // A search for common words only may have left passages unread (R95).
        let all_read = text_answered && !evidence.left_unread();
        let whole_text = bits(
            rows.rarity
                .iter()
                .map(|rarity| all_read && !matches!(rarity, Rarity::LeftOut { .. })),
        );
        let mut of = HashMap::with_capacity(contexts.len());
        for (at, context) in contexts.iter().enumerate() {
            let counts = &rows.counts[at * concepts..][..concepts];
            // The passage was counted for a word that was left out. Without
            // the full text nobody counted it.
            let in_passage = if text_answered {
                bits(counts.iter().map(|count| count.passage > 0))
            } else {
                words.concepts_in(&context.text)
            };
            of.insert(
                context.unit,
                Has {
                    name: bits(counts.iter().map(|count| count.name > 0)),
                    folder: bits(counts.iter().map(|count| count.folder > 0)),
                    text: bits(counts.iter().map(|count| count.document > 0)) & whole_text
                        | in_passage & !whole_text,
                },
            );
        }
        let mut why = Self {
            whole_text,
            names_answered: evidence.names_answered(),
            nowhere: rows
                .rarity
                .iter()
                .all(|rarity| matches!(rarity, Rarity::Nowhere)),
            candidate_has_one: of.values().any(|has| has.any() != 0),
            of,
            shown: HashMap::new(),
        };
        why.show(contexts, rows, rankings, evidence, hydration, unanswered)?;
        // A word that was left out is one of the passage that is shown.
        for (unit, context) in &why.shown {
            if let Some(has) = why.of.get_mut(unit) {
                has.text =
                    has.text & why.whole_text | words.concepts_in(&context.text) & !why.whole_text;
            }
        }
        Ok(why)
    }

    /// Choose the passages of SPEC-0002-R79 for all files that only their
    /// names found, with one read for all of them.
    fn show(
        &mut self,
        contexts: &[&ChunkContext],
        rows: &Rows,
        rankings: &[SourceRanking],
        evidence: &Evidence,
        hydration: &dyn Hydration,
        unanswered: &mut Unanswered,
    ) -> Result<(), RankingError> {
        let elsewhere: HashSet<UnitRef> = rankings
            .iter()
            .filter(|list| list.tag.retriever != RetrieverKind::Filename)
            .flat_map(|list| list.units.iter().copied())
            .collect();
        let found_elsewhere: HashSet<&str> = contexts
            .iter()
            .filter(|context| elsewhere.contains(&context.unit))
            .map(|context| context.doc_id.as_str())
            .collect();
        let by_name: Vec<_> = contexts
            .iter()
            .filter(|context| {
                context.unit.passage().is_some()
                    && !found_elsewhere.contains(context.doc_id.as_str())
                    && self.of.get(&context.unit).is_some_and(|has| has.text != 0)
            })
            .filter_map(|context| Some((context.unit, evidence.place(context.unit)?.file)))
            .collect();
        if by_name.is_empty() {
            return Ok(());
        }
        let files: Vec<_> = by_name.iter().map(|&(_, file)| file).collect();
        let passages = evidence.word_passages(&files, hydration, unanswered)?;
        let weights: Vec<f64> = rows
            .rarity
            .iter()
            .map(|&rarity| weight(rarity).unwrap_or(0.0))
            .collect();
        let chosen: Vec<_> = by_name
            .iter()
            .filter_map(|&(unit, file)| {
                let best = best_passage(
                    passages.iter().filter(|passage| passage.file == file),
                    &weights,
                )?;
                (unit.passage() != Some(best.passage)).then_some((unit, best.passage))
            })
            .collect();
        if chosen.is_empty() {
            return Ok(());
        }
        let ids: Vec<_> = chosen.iter().map(|&(_, passage)| passage).collect();
        let mut read: HashMap<UnitRef, Arc<ChunkContext>> = hydration
            .hydrate(&ids)
            .map_err(RankingError::Store)?
            .into_iter()
            .map(|context| (context.unit, Arc::new(context)))
            .collect();
        self.shown = chosen
            .into_iter()
            .filter_map(|(unit, passage)| Some((unit, read.remove(&UnitRef::Passage(passage))?)))
            .collect();
        Ok(())
    }

    /// What the list whose results are `units` says. `filter` is the report of
    /// the filters of the search.
    pub(crate) fn reasons(
        &self,
        analysis: &QueryAnalysis,
        filter: Option<&FilterReport>,
        units: &[UnitRef],
    ) -> Reasons {
        let words = words_of(&analysis.concepts, self.whole_text);
        // A quoted phrase or an operator keeps files with the words out of the
        // candidates. A filter that acted after the cut may have kept some
        // that it allows out of them.
        let strict = analysis.is_strict();
        let allowed_has_one = match filter {
            Some(report)
                if !strict && !(report.mode == FilterMode::Post && report.possibly_incomplete) =>
            {
                self.candidate_has_one
            }
            _ => !self.nowhere,
        };
        let no_word = no_word(&words, self.names_answered, allowed_has_one);
        let why = units
            .iter()
            .enumerate()
            .map(|(hit_index, unit)| {
                let has = self.of.get(unit).copied().unwrap_or_default();
                HitWhy {
                    hit_index,
                    words: hit_words(has, words.len()),
                }
            })
            .collect();
        Reasons {
            words,
            why,
            no_word,
        }
    }

    /// Bytes that it holds, roughly.
    pub(crate) fn estimated_bytes(&self) -> usize {
        let shown: usize = self
            .shown
            .values()
            .map(|context| context.text.len() + context.path.len() + 192)
            .sum();
        self.of.len() * 40 + shown
    }
}

/// One bit for each of the first 64 that holds.
fn bits(holds: impl Iterator<Item = bool>) -> u64 {
    holds
        .take(MAX_CONCEPTS)
        .enumerate()
        .fold(0, |bits, (at, holds)| bits | u64::from(holds) << at)
}

fn bit(bits: u64, at: usize) -> bool {
    bits >> at & 1 == 1
}

fn words_of(concepts: &[Concept], whole_text: u64) -> Vec<QueryWord> {
    concepts
        .iter()
        .take(MAX_CONCEPTS)
        .enumerate()
        .map(|(at, concept)| QueryWord {
            word: concept.word.clone(),
            whole_text: bit(whole_text, at),
        })
        .collect()
}

fn hit_words(has: Has, words: usize) -> Vec<HitWord> {
    (0..words)
        .filter(|&word| bit(has.any(), word))
        .map(|word| HitWord {
            word,
            in_name: bit(has.name, word),
            in_folder: bit(has.folder, word),
            in_text: bit(has.text, word),
        })
        .collect()
}

/// The passage with the most weight of words, then the first one.
fn best_passage<'a>(
    passages: impl Iterator<Item = &'a WordPassage>,
    weights: &[f64],
) -> Option<&'a WordPassage> {
    let weight_of = |passage: &WordPassage| -> f64 {
        passage
            .counts
            .iter()
            .zip(weights)
            .filter(|&(&count, _)| count > 0)
            .map(|(_, weight)| weight)
            .sum()
    };
    passages.max_by(|left, right| {
        weight_of(left)
            .total_cmp(&weight_of(right))
            .then_with(|| right.ordinal.cmp(&left.ordinal))
            .then_with(|| right.passage.cmp(&left.passage))
    })
}

/// SPEC-0002-R79: whether no file that the search may return has any word.
/// That is only known when both indexes answered for every word.
fn no_word(words: &[QueryWord], names_answered: bool, allowed_has_one: bool) -> bool {
    !words.is_empty()
        && words.iter().all(|word| word.whole_text)
        && names_answered
        && !allowed_has_one
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{FileId, PassageId};

    fn word(whole_text: bool) -> QueryWord {
        QueryWord {
            word: "atlas".into(),
            whole_text,
        }
    }

    /// SPEC-0002-R79: a list says that no file has a word only when the full
    /// text and the names answered for every word.
    #[test]
    fn no_word_needs_both_indexes_to_answer() {
        assert!(no_word(&[word(true), word(true)], true, false));
        // The full text did not answer, or a limit left a word out.
        assert!(!no_word(&[word(true), word(false)], true, false));
        // The names did not answer.
        assert!(!no_word(&[word(true)], false, false));
        // A file has a word.
        assert!(!no_word(&[word(true)], true, true));
        // A query of filters only.
        assert!(!no_word(&[], true, false));
    }

    #[test]
    fn the_passage_with_the_most_weight_of_words_is_the_first_of_them() {
        let passage = |id, ordinal, counts: [u32; 3]| WordPassage {
            passage: PassageId(id),
            file: FileId(1),
            ordinal,
            counts: counts.to_vec(),
        };
        let weights = [1.0, 1.0, 5.0];
        // Two common words weigh less than one rare one, however often.
        let passages = [
            passage(1, 0, [9, 9, 0]),
            passage(2, 2, [0, 0, 1]),
            passage(3, 1, [0, 0, 1]),
        ];
        let best = best_passage(passages.iter(), &weights).map(|passage| passage.passage);
        assert_eq!(best, Some(PassageId(3)));
        assert!(best_passage(std::iter::empty(), &weights).is_none());
    }

    /// A word has one entry, and only when the file has it.
    #[test]
    fn a_hit_names_the_words_that_its_file_has() {
        let has = Has {
            name: 0b001,
            folder: 0b001,
            text: 0b100,
        };
        let entries: Vec<_> = hit_words(has, 3)
            .into_iter()
            .map(|entry| (entry.word, entry.in_name, entry.in_folder, entry.in_text))
            .collect();
        assert_eq!(entries, [(0, true, true, false), (2, false, false, true)]);
    }
}
