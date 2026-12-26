//! What the score of one search is made of, kept for a measurement, and the
//! order that another setting of `score.*` gives to it (SPEC-0003, step S4.8).
//!
//! A fit tries thousands of settings. It reads each question once from the
//! index and computes the rest here, with the score, the comparator, and the
//! rules of the document layer that the pipeline uses. The application has no
//! way to ask for it. [`ScoreInput`] is numbers only.

use super::order::{Keys, by_codes_then_score};
use super::{
    Averages, Counts, Lengths, Meaning, MeaningList, Rarity, ScoreConcept, TextInput, score,
    text_parts, with_reranker,
};
use crate::RankingError;
use crate::document::{Candidate, down_weight_boilerplate};
use seeky_core::{
    ChunkContext, DedupeConfig, DedupeHydration, DocId, RankingConfig, ScoreConfig, UnitRef,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

/// One concept: its place in the byte order of the first forms, and how rare it
/// is. No word.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConceptInput {
    pub rank: u32,
    pub rarity: Rarity,
}

/// One candidate: what its score is made of, and what the order after the score
/// needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CandidateInput {
    /// The number of its document.
    #[serde(rename = "d")]
    pub document: u32,
    /// `p`, `n_name`, `n_folder`, `d` of each concept.
    #[serde(rename = "c")]
    pub counts: Vec<[u32; 4]>,
    /// Tokens of the passage, words of the name, passages of the file.
    #[serde(rename = "l")]
    pub lengths: (Option<u32>, u32, u32),
    #[serde(rename = "m")]
    pub meaning: Meaning,
    /// How many codes of the query its file has (R88).
    #[serde(rename = "k")]
    pub codes: u32,
    /// Its place in the order of equal scores (R89).
    #[serde(rename = "p")]
    pub place: u32,
    /// What the rule for repeated text multiplies its score by (R32).
    #[serde(rename = "f")]
    pub factor: f64,
    /// Candidates of one number are passages of one document with one text.
    #[serde(rename = "s")]
    pub same: u32,
    /// Whether it can be shown. A filter that acts after the score takes a
    /// candidate out of the list and not out of the values of the list.
    #[serde(rename = "v")]
    pub shown: bool,
}

/// The input of the score of one list, and of the order after it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScoreInput {
    /// `length.bm25_b`.
    pub b: f64,
    /// `document.passages_per_document`.
    pub passage_cap: u32,
    /// The usual difference that the score used.
    pub usual_difference: Option<f64>,
    /// Lowest and highest cosine of the list by meaning.
    pub range: Option<(f64, f64)>,
    /// Whether the list by meaning holds as many places as its depth
    /// (SPEC-0010-R94).
    pub full_list: bool,
    /// Tokens of a passage, words of a name, passages of a file.
    pub averages: (f64, f64, f64),
    pub concepts: Vec<ConceptInput>,
    /// The number of documents of the candidates.
    pub documents: u32,
    pub candidates: Vec<CandidateInput>,
}

/// What one search keeps for a measurement. The caller sets `limits`; the pass
/// fills the rest.
#[derive(Clone, Debug, Default)]
pub struct ScoreMeasurement {
    /// Whether the full text has its limits for common words (ADR-0070,
    /// ADR-0104).
    pub limits: bool,
    pub input: ScoreInput,
    /// The path of each document, by its number. It says which file a number
    /// is, and is never written.
    pub paths: Vec<String>,
    /// The documents in the order in which the score shows them.
    pub order: Vec<u32>,
    /// For each document that the reranker read, the highest score of its read
    /// passages, as the pipeline holds it.
    pub reranked: Vec<(u32, f64)>,
    units: Vec<UnitRef>,
    documents: HashMap<DocId, u32>,
    ordered: bool,
}

/// The values of one scored list, as the pool has them.
pub(crate) struct Scored<'a> {
    pub contexts: &'a [&'a ChunkContext],
    pub concepts: &'a [ScoreConcept<'a>],
    pub counts: &'a [Counts],
    pub lengths: &'a [Lengths],
    pub averages: Averages,
    /// Empty without a list by meaning.
    pub meaning: &'a [Meaning],
    pub range: Option<(f64, f64)>,
    pub usual_difference: Option<f64>,
    pub keys: &'a Keys,
}

impl ScoreMeasurement {
    /// A measurement of a search with or without the limits of the full text.
    #[must_use]
    pub fn new(limits: bool) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// Keep what the score of the list was made of.
    pub(crate) fn scored(&mut self, list: &Scored<'_>, ranking: &RankingConfig) {
        let width = list.concepts.len();
        let mut by_form: Vec<usize> = (0..width).collect();
        by_form.sort_by_key(|&at| list.concepts[at].first_form);
        let mut rank = vec![0_u32; width];
        for (place, &at) in (0_u32..).zip(&by_form) {
            rank[at] = place;
        }
        let mut in_order: Vec<usize> = (0..list.contexts.len()).collect();
        in_order.sort_by(|&left, &right| {
            list.keys
                .tie(list.contexts[left].unit, list.contexts[right].unit)
        });
        let mut places = vec![0_u32; list.contexts.len()];
        for (place, &at) in (0_u32..).zip(&in_order) {
            places[at] = place;
        }
        self.paths.clear();
        self.documents.clear();
        self.units = list.contexts.iter().map(|context| context.unit).collect();
        let candidates = list
            .contexts
            .iter()
            .enumerate()
            .map(|(at, context)| {
                let next = u32::try_from(self.documents.len()).unwrap_or(u32::MAX);
                let document = *self
                    .documents
                    .entry(context.doc_id.clone())
                    .or_insert_with(|| {
                        self.paths.push(context.path.clone());
                        next
                    });
                let lengths = list.lengths[at];
                CandidateInput {
                    document,
                    counts: list.counts[at * width..][..width]
                        .iter()
                        .map(|count| [count.passage, count.name, count.folder, count.document])
                        .collect(),
                    lengths: (
                        lengths.passage_tokens,
                        lengths.name_words,
                        lengths.file_passages,
                    ),
                    meaning: list.meaning.get(at).copied().unwrap_or(Meaning::NoVector),
                    codes: list.keys.codes(context.unit),
                    place: places[at],
                    factor: 1.0,
                    same: u32::try_from(at).unwrap_or(u32::MAX),
                    shown: false,
                }
            })
            .collect();
        let averages = list.averages;
        self.input = ScoreInput {
            b: ranking.length.bm25_b,
            passage_cap: u32::try_from(ranking.document.passages_per_document).unwrap_or(u32::MAX),
            usual_difference: list.usual_difference,
            range: list.range,
            full_list: self.input.full_list,
            averages: (
                averages.passage_tokens,
                averages.name_words,
                averages.file_passages,
            ),
            concepts: list
                .concepts
                .iter()
                .zip(rank)
                .map(|(concept, rank)| ConceptInput {
                    rank,
                    rarity: concept.rarity,
                })
                .collect(),
            documents: u32::try_from(self.documents.len()).unwrap_or(u32::MAX),
            candidates,
        };
    }

    /// Keep what the document layer does with each candidate that can be shown:
    /// which passages have one text, and what R32 multiplies their score by.
    pub(crate) fn grouped(
        &mut self,
        candidates: &[Candidate],
        hydration: Option<&dyn DedupeHydration>,
        config: &DedupeConfig,
    ) -> Result<(), RankingError> {
        // Each candidate with a score of 1, so that the rule gives its factor.
        let mut factors: Vec<Candidate> = candidates.to_vec();
        for candidate in &mut factors {
            candidate.score = 1.0;
        }
        let hashes: Vec<[u8; 32]> = factors.iter().filter_map(|c| c.content_hash).collect();
        if let Some(hydration) = hydration
            && config.enabled
            && !hashes.is_empty()
        {
            let frequencies = hydration
                .passage_document_frequencies(&hashes)
                .map_err(RankingError::Store)?
                .into_iter()
                .collect();
            down_weight_boilerplate(&mut factors, config, &frequencies);
        }
        let at: HashMap<UnitRef, usize> = self.units.iter().copied().zip(0..).collect();
        let mut first: HashMap<(&str, [u8; 32]), u32> = HashMap::new();
        for candidate in &factors {
            let Some(&at) = at.get(&candidate.unit) else {
                continue;
            };
            let input = &mut self.input.candidates[at];
            input.shown = true;
            input.factor = candidate.score;
            if let Some(hash) = candidate.content_hash {
                input.same = *first
                    .entry((candidate.doc_id.as_str(), hash))
                    .or_insert(input.same);
            }
        }
        Ok(())
    }

    /// Keep the order that the score gave, before a reranker changes it.
    pub(crate) fn shown<'a>(&mut self, documents: impl Iterator<Item = &'a DocId>) {
        if self.ordered {
            return;
        }
        self.ordered = true;
        self.order.clear();
        let mut seen = vec![false; self.paths.len()];
        for document in documents {
            if let Some(&number) = self.documents.get(document)
                && !std::mem::replace(&mut seen[number as usize], true)
            {
                self.order.push(number);
            }
        }
    }

    /// Keep what the reranker says of the documents that it read.
    pub(crate) fn read_by_reranker(&mut self, scores: &BTreeMap<UnitRef, f32>) {
        let mut best: BTreeMap<u32, f64> = BTreeMap::new();
        for (unit, candidate) in self.units.iter().zip(&self.input.candidates) {
            if let Some(&value) = scores.get(unit) {
                let value = f64::from(value);
                let of = best.entry(candidate.document).or_insert(value);
                *of = of.max(value);
            }
        }
        self.reranked = best.into_iter().collect();
    }
}

/// One [`ScoreInput`], ready to be ordered under many settings.
pub struct Replay<'a> {
    input: &'a ScoreInput,
    /// Stand-ins for the first forms: the score only reads their byte order.
    forms: Vec<String>,
    counts: Vec<Counts>,
    lengths: Vec<Lengths>,
    meaning: Vec<Meaning>,
}

impl<'a> Replay<'a> {
    /// `None` for an input whose parts do not fit each other, as a damaged file
    /// can give.
    #[must_use]
    pub fn new(input: &'a ScoreInput) -> Option<Self> {
        let width = input.concepts.len();
        let fits = input.candidates.iter().all(|candidate| {
            candidate.counts.len() == width
                && candidate.document < input.documents
                && (candidate.same as usize) < input.candidates.len()
        });
        if !fits || input.documents as usize > input.candidates.len() {
            return None;
        }
        Some(Self {
            input,
            forms: input
                .concepts
                .iter()
                .map(|concept| format!("{:010}", concept.rank))
                .collect(),
            counts: input
                .candidates
                .iter()
                .flat_map(|candidate| &candidate.counts)
                .map(|&[passage, name, folder, document]| Counts {
                    passage,
                    name,
                    folder,
                    document,
                })
                .collect(),
            lengths: input
                .candidates
                .iter()
                .map(|candidate| Lengths {
                    passage_tokens: candidate.lengths.0,
                    name_words: candidate.lengths.1,
                    file_passages: candidate.lengths.2,
                })
                .collect(),
            meaning: input.candidates.iter().map(|c| c.meaning).collect(),
        })
    }

    /// The numbers of the documents, best first, under `config`. `usual` takes
    /// the place of the usual difference of the input. `reranker` adds its
    /// weight times the value of each document that it read (ADR-0110,
    /// decision 12).
    ///
    /// # Errors
    ///
    /// A cosine that is not finite.
    pub fn order(
        &self,
        config: &ScoreConfig,
        usual: Option<f64>,
        reranker: Option<(f64, &[(u32, f64)])>,
    ) -> Result<Vec<u32>, RankingError> {
        let input = self.input;
        let concepts: Vec<ScoreConcept<'_>> = self
            .forms
            .iter()
            .zip(&input.concepts)
            .map(|(first_form, concept)| ScoreConcept {
                first_form,
                rarity: concept.rarity,
            })
            .collect();
        let list = input.range.map(|(lowest, highest)| MeaningList {
            lowest,
            highest,
            usual_difference: usual.or(input.usual_difference),
            candidates: &self.meaning,
        });
        let scores = score(
            &TextInput {
                concepts: &concepts,
                counts: &self.counts,
                lengths: &self.lengths,
                averages: Averages {
                    passage_tokens: input.averages.0,
                    name_words: input.averages.1,
                    file_passages: input.averages.2,
                },
                config,
                b: input.b,
            },
            list.as_ref(),
        )?;

        /// What a candidate or a document is ordered by.
        type Standing = (u32, f64, u32);
        let compare = |left: &Standing, right: &Standing| {
            by_codes_then_score((left.0, left.1), (right.0, right.1))
                .then_with(|| left.2.cmp(&right.2))
        };
        let mut passages: Vec<(Standing, usize)> = input
            .candidates
            .iter()
            .zip(&scores.candidates)
            .enumerate()
            .filter(|(_, (candidate, _))| candidate.shown)
            .map(|(at, (candidate, scored))| ((candidate.codes, scored.score, candidate.place), at))
            .collect();
        passages.sort_unstable_by(|left, right| compare(&left.0, &right.0));

        // As the pipeline does it: the cap of a document first, then one of the
        // passages with one text, then the factor for repeated text.
        let mut taken = vec![0_u32; input.documents as usize];
        let mut seen = vec![false; input.candidates.len()];
        let mut best: Vec<Option<Standing>> = vec![None; input.documents as usize];
        for ((codes, value, place), at) in passages {
            let candidate = &input.candidates[at];
            let document = candidate.document as usize;
            if taken[document] >= input.passage_cap {
                continue;
            }
            taken[document] += 1;
            if std::mem::replace(&mut seen[candidate.same as usize], true) {
                continue;
            }
            let standing = (codes, value * candidate.factor, place);
            if best[document].is_none_or(|old| compare(&standing, &old) == Ordering::Less) {
                best[document] = Some(standing);
            }
        }
        if let Some((weight, read)) = reranker {
            for &(document, r) in read {
                if let Some(Some(standing)) = best.get_mut(document as usize) {
                    standing.1 = with_reranker(standing.1, weight, r);
                }
            }
        }
        let mut documents: Vec<(Standing, u32)> = (0..)
            .zip(best)
            .filter_map(|(number, standing)| Some((standing?, number)))
            .collect();
        documents.sort_unstable_by(|left, right| compare(&left.0, &right.0));
        Ok(documents.into_iter().map(|(_, number)| number).collect())
    }
}

/// Whether SPEC-0010-R85 "one more word is worth more than any repetition of
/// the others, for up to four words" holds with `config`: words of one rarity,
/// passages of the average length, counts in the passage only.
#[must_use]
pub fn holds_one_more_word(config: &ScoreConfig, b: f64) -> bool {
    const WORDS: usize = 4;
    let concepts = [ScoreConcept {
        first_form: "",
        rarity: Rarity::Passages { with: 1, of: 100 },
    }; WORDS];
    let lengths = [Lengths {
        passage_tokens: None,
        name_words: 0,
        file_passages: 0,
    }; 2];
    (1..=WORDS).all(|had| {
        let mut counts = [Counts::default(); 2 * WORDS];
        for count in &mut counts[..had] {
            count.passage = 1;
        }
        // The most that repetition can give: a count without end.
        for count in &mut counts[WORDS..WORDS + had - 1] {
            count.passage = u32::MAX;
        }
        let parts = text_parts(&TextInput {
            concepts: &concepts,
            counts: &counts,
            lengths: &lengths,
            averages: Averages::default(),
            config,
            b,
        });
        parts.text[0] > parts.text[1]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORD: ConceptInput = ConceptInput {
        rank: 0,
        rarity: Rarity::Passages { with: 10, of: 100 },
    };

    /// A candidate with `places` of the one word, shown, with no meaning.
    fn candidate(document: u32, places: u32, place: u32) -> CandidateInput {
        CandidateInput {
            document,
            counts: vec![[places, 0, 0, 0]],
            lengths: (None, 1, 1),
            meaning: Meaning::NoVector,
            codes: 0,
            place,
            factor: 1.0,
            same: place,
            shown: true,
        }
    }

    fn input(documents: u32, candidates: Vec<CandidateInput>) -> ScoreInput {
        ScoreInput {
            b: 0.75,
            passage_cap: 2,
            concepts: vec![WORD],
            documents,
            candidates,
            ..ScoreInput::default()
        }
    }

    fn order(input: &ScoreInput, reranker: Option<(f64, &[(u32, f64)])>) -> Vec<u32> {
        Replay::new(input)
            .expect("the parts fit")
            .order(&ScoreConfig::default(), None, reranker)
            .expect("finite values")
    }

    /// SPEC-0010-R87, R88, R89: more codes, then the score, then the place.
    #[test]
    fn documents_stand_by_codes_then_score_then_place() {
        let mut code = candidate(3, 1, 3);
        code.codes = 1;
        let input = input(
            4,
            vec![
                candidate(0, 1, 1),
                candidate(1, 1, 0),
                candidate(2, 5, 2),
                code,
            ],
        );
        assert_eq!(order(&input, None), [3, 2, 1, 0]);
    }

    /// The document layer of the pipeline: a passage that is not shown gives no
    /// value, the cap comes before the passages with one text, and the factor of
    /// R32 lowers what is left.
    #[test]
    fn the_document_layer_is_replayed() {
        let base = |first: CandidateInput| input(2, vec![first, candidate(1, 3, 1)]);
        assert_eq!(order(&base(candidate(0, 9, 0)), None), [0, 1]);

        let mut hidden = candidate(0, 9, 0);
        hidden.shown = false;
        assert_eq!(order(&base(hidden), None), [1]);

        let mut boiler = candidate(0, 9, 0);
        boiler.factor = 0.1;
        assert_eq!(order(&base(boiler), None), [1, 0]);

        // The passage beyond the cap would be the best one after the factor,
        // and two passages of one text take two places of the cap.
        let mut first = candidate(0, 9, 0);
        first.factor = 0.1;
        let mut twin = candidate(0, 8, 1);
        twin.same = 0;
        let third = candidate(0, 7, 2);
        let input = input(2, vec![first, twin, third, candidate(1, 3, 3)]);
        assert_eq!(order(&input, None), [1, 0]);
    }

    /// ADR-0110, decision 12: the reranker adds to the score of what it read.
    #[test]
    fn the_reranker_adds_its_weight_to_what_it_read() {
        let mut code = candidate(2, 1, 2);
        code.codes = 1;
        let input = input(3, vec![candidate(0, 5, 0), candidate(1, 4, 1), code]);
        assert_eq!(order(&input, None), [2, 0, 1]);
        assert_eq!(order(&input, Some((0.5, &[(1, 0.9)]))), [2, 1, 0]);
        assert_eq!(order(&input, Some((0.0, &[(1, 0.9)]))), [2, 0, 1]);
    }

    /// SPEC-0010-R32: the factor for repeated text is part of the score.
    #[test]
    fn repeated_text_lowers_the_score_in_a_replay() {
        let mut repeated = candidate(0, 5, 0);
        repeated.factor = 0.5;
        let input = input(2, vec![repeated, candidate(1, 4, 1)]);
        assert_eq!(order(&input, None), [1, 0]);
    }

    /// A damaged file gives no replay and no panic.
    #[test]
    fn parts_that_do_not_fit_are_refused() {
        let good = input(1, vec![candidate(0, 1, 0)]);
        assert!(Replay::new(&good).is_some());
        let mut short = good.clone();
        short.candidates[0].counts.clear();
        let mut outside = good.clone();
        outside.candidates[0].document = 1;
        let mut many = good.clone();
        many.documents = u32::MAX;
        let mut other = good;
        other.candidates[0].same = 7;
        for input in [short, outside, many, other] {
            assert!(Replay::new(&input).is_none());
        }
    }

    /// SPEC-0010-R85: the saturations of the grid of ADR-0110 that hold the
    /// rule, decided by the rule.
    #[test]
    fn a_saturation_that_lets_repetition_win_does_not_hold_the_rule() {
        for (saturation, holds) in [(0.2, true), (0.3, true), (0.5, false), (0.8, false)] {
            for text_power in [1.0, 2.0] {
                let config = ScoreConfig {
                    saturation,
                    text_power,
                    ..ScoreConfig::default()
                };
                assert_eq!(holds_one_more_word(&config, 0.75), holds, "{saturation}");
            }
        }
    }

    /// The time of one order, the unit of a fit (step S4.8).
    #[test]
    #[ignore = "microbenchmark, run by hand (plan 2026-12-25-search-ranking S4.8)"]
    #[allow(clippy::print_stdout)]
    fn replay_microbenchmark() {
        const CANDIDATES: u32 = 440;
        let candidates = (0..CANDIDATES)
            .map(|at| {
                let mut one = candidate(at % 300, 0, at);
                one.counts = (0..5).map(|k| [(at + k) % 3, at % 2, 0, at % 5]).collect();
                one.meaning = Meaning::InList(f64::from(at % 97) / 97.0);
                one
            })
            .collect();
        let mut input = input(300, candidates);
        input.concepts = (0..5).map(|rank| ConceptInput { rank, ..WORD }).collect();
        input.range = Some((0.0, 1.0));
        let replay = Replay::new(&input).expect("fits");
        let started = std::time::Instant::now();
        const ROUNDS: u32 = 20_000;
        for _ in 0..ROUNDS {
            std::hint::black_box(
                replay
                    .order(&ScoreConfig::default(), None, None)
                    .expect("finite"),
            );
        }
        println!("one order: {:?}", started.elapsed() / ROUNDS);
    }
}
