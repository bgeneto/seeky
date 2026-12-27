//! The one relevance score of a candidate (SPEC-0010-R85, R86, §5.9; ADR-0110).
//!
//! No I/O, no clock, no state: counts and cosines come in, the parts and the
//! score go out. `evidence` reads the counts, `pool` scores the candidates of
//! a list, `order` is the one order of §5.9, and `why` says of each result
//! which words it has.
//!
//! For each candidate, with the values of `score.*` at their initial values
//! and `b` = `length.bm25_b`:
//!
//! ```text
//! w       = ln(1 + (N − n + 0.5) / (n + 0.5))                      for each concept
//! L       = 1 − b + b · length / average                           1 when the average is 0
//! y       = d / L_document
//! x       = p / L_passage + 40 · n_name / L_name + 3 · n_folder + 0.05 · y
//! has     = 1 when p + n_name + n_folder > 0, else y / (y + 1.2)
//! text    = ( Σ w · x / (x + 0.3)  /  Σ w )²                       0 when Σ w = 0
//! cover   = largest Σ w · has / (Σ w + m) among the candidates     0 when Σ w = 0
//! a       = the smaller of 0.6 and 0.2 + 3 · (1 − cover)
//! meaning = 0.7 · (cosine − lowest) / the larger of (highest − lowest) and u
//! score   = a · meaning + (1 − a) · text
//! ```
//!
//! `40`, `3`, `0.05` are `name_weight`, `folder_weight`, `document_weight`;
//! `0.3` is `saturation`; the power `2` is `text_power`; `0.7` is
//! `meaning_height`; `0.6`, `0.2`, `3` are `share_max`, `share_min`,
//! `share_slope`; `1.2` is `cover_saturation`. `m` is the weight of the words
//! that no file has, each as rare as a word can be (ADR-0115).

pub(crate) mod evidence;
pub mod measure;
pub(crate) mod order;
pub(crate) mod pool;
pub(crate) mod why;

use crate::RankingError;
use seeky_core::ScoreConfig;
use serde::{Deserialize, Serialize};

/// What is known of how rare a concept is, which gives its `N` and `n`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Rarity {
    /// Some passage has it: passages of the text index.
    Passages { with: u64, of: u64 },
    /// Only names or folders have it: files of the table of names.
    Files { with: u64, of: u64 },
    /// A limit left it out of the search (SPEC-0010-R63), so nobody counted
    /// it: `n` is the share of that limit times the passages.
    LeftOut { share: f64, of: u64 },
    /// No file has it. It takes part in no sum of the text, because it cannot
    /// tell one file from another; in the cover it is a word that is missing
    /// (ADR-0115).
    Nowhere,
}

/// One concept of the query (SPEC-0010-R78).
#[derive(Clone, Copy, Debug)]
pub struct ScoreConcept<'a> {
    /// Its first form. Only the byte order is used: the sums run in it.
    pub first_form: &'a str,
    pub rarity: Rarity,
}

/// What one candidate has of one concept (§5.9).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    /// `p`: places in the passage.
    pub passage: u32,
    /// `n_name`: words of the file name that have it.
    pub name: u32,
    /// `n_folder`: folders that have it.
    pub folder: u32,
    /// `d`: places in all passages of the file.
    pub document: u32,
}

/// The lengths that divide the counts of one candidate.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Lengths {
    /// Tokens of the passage; `None` for a passage that the search by text did
    /// not match, which counts as one of the average length.
    pub passage_tokens: Option<u32>,
    /// Words of the file name.
    pub name_words: u32,
    /// Passages of the file.
    pub file_passages: u32,
}

/// The averages of [`Lengths`] over the index. An average of 0 (unknown, or an
/// index that is not available) divides nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Averages {
    pub passage_tokens: f64,
    pub name_words: f64,
    pub file_passages: f64,
}

/// What the text part needs for one list of candidates.
#[derive(Clone, Copy, Debug)]
pub struct TextInput<'a> {
    pub concepts: &'a [ScoreConcept<'a>],
    /// Flat rows: for each candidate one entry for each concept, in the order
    /// of `concepts`.
    pub counts: &'a [Counts],
    /// One for each candidate; its length is the number of candidates.
    pub lengths: &'a [Lengths],
    pub averages: Averages,
    pub config: &'a ScoreConfig,
    /// `length.bm25_b`.
    pub b: f64,
}

/// What is known of the meaning of one candidate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Meaning {
    /// A file without text, or a passage that still waits for its vector.
    NoVector,
    /// It has a vector and is not in the list by meaning.
    OutsideList,
    /// Its cosine in the list by meaning.
    InList(f64),
}

/// The list by meaning of one search.
#[derive(Clone, Copy, Debug)]
pub struct MeaningList<'a> {
    pub lowest: f64,
    pub highest: f64,
    /// `usual_cosine_range` of the manifest of the model; `None` when unknown.
    pub usual_difference: Option<f64>,
    /// One for each candidate, in the order of [`TextInput::lengths`].
    pub candidates: &'a [Meaning],
}

/// The text part of a list of candidates.
#[derive(Clone, Debug, PartialEq)]
pub struct TextParts {
    /// `cover`: how much of the query the best candidate has.
    pub cover: f64,
    /// `text` of each candidate.
    pub text: Vec<f64>,
}

/// The parts and the score of one candidate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CandidateScore {
    pub text: f64,
    pub meaning: f64,
    pub score: f64,
}

/// The scores of a list of candidates.
#[derive(Clone, Debug, PartialEq)]
pub struct Scores {
    pub cover: f64,
    /// `a`: the share of meaning. Also computed without a list by meaning,
    /// where the score is the text part alone.
    pub meaning_share: f64,
    pub candidates: Vec<CandidateScore>,
}

/// The weight `w` of a concept; `None` for one that takes no part.
#[must_use]
pub fn weight(rarity: Rarity) -> Option<f64> {
    let (of, with) = match rarity {
        Rarity::Passages { with, of } | Rarity::Files { with, of } => (of as f64, with as f64),
        Rarity::LeftOut { share, of } => (of as f64, share * of as f64),
        Rarity::Nowhere => return None,
    };
    // Counts are read at different moments or estimated. A word cannot be in
    // more than all of them; without the bound the weight turns negative or NaN.
    let with = with.max(0.0).min(of);
    // `ln_1p` keeps the weight of a word that is everywhere above 0.
    Some(((of - with + 0.5) / (with + 0.5)).ln_1p())
}

/// The text part alone, for a list without meaning (the quick list).
///
/// # Panics
///
/// When `counts` is not one row of `concepts.len()` for each of `lengths`.
#[must_use]
pub fn text_parts(input: &TextInput<'_>) -> TextParts {
    let TextInput {
        concepts,
        counts,
        lengths,
        averages,
        config,
        b,
    } = *input;
    assert_eq!(
        counts.len(),
        concepts.len() * lengths.len(),
        "one row of counts for each candidate"
    );
    // The column and the weight of each concept that takes part, in the order
    // in which the terms are added, so that the order of the words of a query
    // changes no bit.
    let mut terms: Vec<(usize, f64)> = concepts
        .iter()
        .enumerate()
        .filter_map(|(column, concept)| Some((column, weight(concept.rarity)?)))
        .collect();
    terms.sort_by_key(|&(column, _)| concepts[column].first_form);
    let total: f64 = terms.iter().map(|&(_, w)| w).sum();
    // A word that no file has takes no part in the text, but the words of the
    // query are then not all found: it counts as a word that is missing.
    let nowhere = concepts.len() - terms.len();
    let of = concepts
        .iter()
        .filter_map(|concept| match concept.rarity {
            Rarity::Passages { of, .. } | Rarity::Files { of, .. } | Rarity::LeftOut { of, .. } => {
                Some(of)
            }
            Rarity::Nowhere => None,
        })
        .max()
        .unwrap_or(0);
    let missing = nowhere as f64 * weight(Rarity::Passages { with: 0, of }).unwrap_or(0.0);

    let mut cover = 0.0_f64;
    let text = lengths
        .iter()
        .enumerate()
        .map(|(candidate, length)| {
            if terms.is_empty() {
                return 0.0;
            }
            let row = &counts[candidate * concepts.len()..][..concepts.len()];
            let passage = length
                .passage_tokens
                .map_or(1.0, |tokens| divisor(tokens, averages.passage_tokens, b));
            let name = divisor(length.name_words, averages.name_words, b);
            let document = divisor(length.file_passages, averages.file_passages, b);
            let mut matched = 0.0;
            let mut had = 0.0;
            for &(column, w) in &terms {
                let count = row[column];
                let elsewhere = f64::from(count.document) / document;
                let evidence = f64::from(count.passage) / passage
                    + config.name_weight * (f64::from(count.name) / name)
                    + config.folder_weight * f64::from(count.folder)
                    + config.document_weight * elsewhere;
                matched += w * saturate(evidence, config.saturation);
                had += w * if count.passage > 0 || count.name > 0 || count.folder > 0 {
                    1.0
                } else {
                    saturate(elsewhere, config.cover_saturation)
                };
            }
            cover = cover.max(had / (total + missing));
            (matched / total).powf(config.text_power)
        })
        .collect();
    TextParts { cover, text }
}

/// `L`: what a count is divided by, for a length and its average.
fn divisor(length: u32, average: f64, b: f64) -> f64 {
    if average > 0.0 {
        // Above 0 also for a length of 0 with `b` = 1, which would divide by 0.
        (1.0 - b + b * (f64::from(length) / average)).max(f64::EPSILON)
    } else {
        1.0
    }
}

/// `x / (x + half)`, from 0 to 1. Written so that a larger `x` never gives a
/// smaller value after rounding, and so that an `x` that overflowed gives 1
/// and not NaN.
fn saturate(x: f64, half: f64) -> f64 {
    1.0 - half / (x + half)
}

/// The score of a document that the reranker read (SPEC-0010-R91): its score
/// and `r`, the highest probability of its read passages, with `weight`.
#[must_use]
pub fn with_reranker(score: f64, weight: f64, r: f64) -> f64 {
    score + weight * r
}

/// The score of each candidate (§5.9).
///
/// `meaning` is `None` when there is no list by meaning.
///
/// # Errors
///
/// [`RankingError::NonFiniteScore`] for a cosine that is not finite.
///
/// # Panics
///
/// As [`text_parts`], and when the list does not have one entry for each
/// candidate.
pub fn score(
    input: &TextInput<'_>,
    meaning: Option<&MeaningList<'_>>,
) -> Result<Scores, RankingError> {
    if let Some(list) = meaning {
        assert_eq!(
            list.candidates.len(),
            input.lengths.len(),
            "one meaning for each candidate"
        );
        let finite = |of: &Meaning| !matches!(of, Meaning::InList(cosine) if !cosine.is_finite());
        if !(list.lowest.is_finite()
            && list.highest.is_finite()
            && list.candidates.iter().all(finite))
        {
            return Err(RankingError::NonFiniteScore { retriever: "dense" });
        }
    }
    let TextParts { cover, text } = text_parts(input);
    let config = input.config;
    let share = (config.share_min + config.share_slope * (1.0 - cover)).min(config.share_max);
    let candidates = text
        .into_iter()
        .enumerate()
        .map(|(candidate, text)| {
            let without = CandidateScore {
                text,
                meaning: 0.0,
                score: text,
            };
            let Some(list) = meaning else {
                return without;
            };
            let meaning = match list.candidates[candidate] {
                Meaning::NoVector => return without,
                Meaning::OutsideList => 0.0,
                Meaning::InList(cosine) => {
                    // The usual difference of the model is the smallest divisor,
                    // so that a list cut short does not stretch its few cosines.
                    let range =
                        (list.highest - list.lowest).max(list.usual_difference.unwrap_or(0.0));
                    if range > 0.0 {
                        // A cosine of the list lies inside it; the bounds hold
                        // also for one that does not.
                        config.meaning_height * ((cosine - list.lowest) / range).clamp(0.0, 1.0)
                    } else {
                        0.0
                    }
                }
            };
            CandidateScore {
                text,
                meaning,
                score: share * meaning + (1.0 - share) * text,
            }
        })
        .collect();
    Ok(Scores {
        cover,
        meaning_share: share,
        candidates,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic xorshift64*: fixed seeds, no dependency.
    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }

        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, bound: u64) -> u64 {
            self.next() % bound
        }

        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }

        fn pick<T: Copy>(&mut self, items: &[T]) -> T {
            items[self.below(items.len() as u64) as usize]
        }
    }

    const CASES: u64 = 3000;

    /// The values that the examples of this module were worked out with. They
    /// test the formula, so a new default leaves them alone.
    const BY_HAND: ScoreConfig = ScoreConfig {
        saturation: 0.3,
        name_weight: 40.0,
        folder_weight: 3.0,
        document_weight: 0.1,
        text_power: 2.0,
        meaning_height: 0.5,
        share_min: 0.1,
        share_slope: 3.0,
        share_max: 0.8,
        cover_saturation: 1.2,
    };

    /// A list of candidates that owns its parts.
    #[derive(Clone, Debug)]
    struct Case {
        forms: Vec<String>,
        rarity: Vec<Rarity>,
        counts: Vec<Counts>,
        lengths: Vec<Lengths>,
        averages: Averages,
        config: ScoreConfig,
        b: f64,
        /// lowest, highest, usual difference, one meaning for each candidate.
        list: Option<(f64, f64, Option<f64>, Vec<Meaning>)>,
    }

    impl Case {
        fn new(rarity: &[Rarity], candidates: &[(&[Counts], Lengths)]) -> Self {
            Self {
                forms: (0..rarity.len()).map(|k| format!("word{k:02}")).collect(),
                rarity: rarity.to_vec(),
                counts: candidates
                    .iter()
                    .flat_map(|(row, _)| row.to_vec())
                    .collect(),
                lengths: candidates.iter().map(|(_, lengths)| *lengths).collect(),
                averages: Averages {
                    passage_tokens: 100.0,
                    name_words: 4.0,
                    file_passages: 2.0,
                },
                config: BY_HAND,
                b: 0.75,
                list: None,
            }
        }

        fn with_list(
            mut self,
            lowest: f64,
            highest: f64,
            usual: Option<f64>,
            candidates: &[Meaning],
        ) -> Self {
            self.list = Some((lowest, highest, usual, candidates.to_vec()));
            self
        }

        fn concepts(&self) -> Vec<ScoreConcept<'_>> {
            self.forms
                .iter()
                .zip(&self.rarity)
                .map(|(first_form, rarity)| ScoreConcept {
                    first_form,
                    rarity: *rarity,
                })
                .collect()
        }

        fn try_run(&self) -> Result<Scores, RankingError> {
            let concepts = self.concepts();
            let input = TextInput {
                concepts: &concepts,
                counts: &self.counts,
                lengths: &self.lengths,
                averages: self.averages,
                config: &self.config,
                b: self.b,
            };
            let list = self
                .list
                .as_ref()
                .map(|(lowest, highest, usual, candidates)| MeaningList {
                    lowest: *lowest,
                    highest: *highest,
                    usual_difference: *usual,
                    candidates,
                });
            score(&input, list.as_ref())
        }

        fn run(&self) -> Scores {
            self.try_run().expect("finite cosines")
        }
    }

    fn counts(passage: u32, name: u32, folder: u32, document: u32) -> Counts {
        Counts {
            passage,
            name,
            folder,
            document,
        }
    }

    /// A passage of the average length, one passage in its file.
    const AVERAGE: Lengths = Lengths {
        passage_tokens: Some(100),
        name_words: 4,
        file_passages: 2,
    };

    /// A word in a tenth of the passages.
    const RARE: Rarity = Rarity::Passages { with: 10, of: 100 };

    #[track_caller]
    fn close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= 1e-12,
            "{actual} is not {expected}"
        );
    }

    /// An ordinary random list: the inputs a search can produce.
    fn random_case(rng: &mut Rng) -> Case {
        let words = rng.below(7) as usize;
        let candidates = rng.below(8) as usize;
        let rarity: Vec<Rarity> = (0..words)
            .map(|_| {
                let of = 1 + rng.below(5000);
                let with = rng.below(of + 1);
                match rng.below(4) {
                    0 => Rarity::Passages { with, of },
                    1 => Rarity::Files { with, of },
                    2 => Rarity::LeftOut {
                        share: rng.pick(&[0.1, 0.5]),
                        of,
                    },
                    _ => Rarity::Nowhere,
                }
            })
            .collect();
        let count = |rng: &mut Rng| {
            if rng.below(2) == 0 {
                0
            } else {
                rng.below(9) as u32
            }
        };
        let rows = (0..words * candidates)
            .map(|_| counts(count(rng), count(rng), count(rng), count(rng)))
            .collect();
        let lengths = (0..candidates)
            .map(|_| Lengths {
                passage_tokens: (rng.below(3) != 0).then(|| 1 + rng.below(400) as u32),
                name_words: 1 + rng.below(12) as u32,
                file_passages: 1 + rng.below(60) as u32,
            })
            .collect();
        let average = |rng: &mut Rng, scale: f64| {
            if rng.below(8) == 0 {
                0.0
            } else {
                0.5 + rng.unit() * scale
            }
        };
        let share_min = rng.unit() * 0.5;
        let list = (rng.below(4) != 0).then(|| {
            let lowest = rng.unit() - 0.5;
            let width = if rng.below(6) == 0 {
                0.0
            } else {
                rng.unit() * 0.5
            };
            let highest = lowest + width;
            let usual = (rng.below(2) == 0).then(|| 0.01 + rng.unit());
            let meanings = (0..candidates)
                .map(|_| match rng.below(4) {
                    0 => Meaning::NoVector,
                    1 => Meaning::OutsideList,
                    _ => Meaning::InList(lowest + rng.unit() * width),
                })
                .collect();
            (lowest, highest, usual, meanings)
        });
        let mut forms: Vec<String> = (0..words).map(|k| format!("w{k}")).collect();
        for k in (1..words).rev() {
            forms.swap(k, rng.below(k as u64 + 1) as usize);
        }
        Case {
            forms,
            rarity,
            counts: rows,
            lengths,
            averages: Averages {
                passage_tokens: average(rng, 300.0),
                name_words: average(rng, 8.0),
                file_passages: average(rng, 30.0),
            },
            config: ScoreConfig {
                saturation: 0.05 + rng.unit(),
                name_weight: rng.unit() * 80.0,
                folder_weight: rng.unit() * 6.0,
                document_weight: rng.unit() * 0.3,
                text_power: rng.pick(&[1.0, 2.0, 2.5]),
                meaning_height: rng.unit(),
                share_min,
                share_slope: rng.unit() * 5.0,
                share_max: share_min + rng.unit() * (1.0 - share_min),
                cover_saturation: 0.1 + rng.unit() * 3.0,
            },
            b: rng.unit(),
            list,
        }
    }

    /// §5.9 as it stands in SPEC-0010, written apart from the module: plain
    /// loops, no shared helper.
    fn reference(case: &Case) -> Scores {
        let words = case.forms.len();
        let mut order: Vec<usize> = (0..words).collect();
        order.sort_by(|&i, &j| case.forms[i].as_bytes().cmp(case.forms[j].as_bytes()));
        let w: Vec<Option<f64>> = case
            .rarity
            .iter()
            .map(|rarity| {
                let (big_n, n) = match *rarity {
                    Rarity::Passages { with, of } | Rarity::Files { with, of } => {
                        (of as f64, with as f64)
                    }
                    Rarity::LeftOut { share, of } => (of as f64, share * of as f64),
                    Rarity::Nowhere => return None,
                };
                Some((1.0 + (big_n - n + 0.5) / (n + 0.5)).ln())
            })
            .collect();
        // Each word that no file has is as rare as a word can be here.
        let mut most = 0;
        let mut nowhere = 0.0;
        for rarity in &case.rarity {
            match *rarity {
                Rarity::Passages { of, .. }
                | Rarity::Files { of, .. }
                | Rarity::LeftOut { of, .. } => most = most.max(of),
                Rarity::Nowhere => nowhere += 1.0,
            }
        }
        let sum_missing = nowhere * (1.0 + (most as f64 + 0.5) / 0.5).ln();
        let length_divisor = |length: f64, average: f64| {
            if average == 0.0 {
                1.0
            } else {
                1.0 - case.b + case.b * length / average
            }
        };
        let cfg = &case.config;
        let mut cover = 0.0_f64;
        let mut texts = Vec::new();
        for c in 0..case.lengths.len() {
            let lengths = case.lengths[c];
            let l_passage = match lengths.passage_tokens {
                Some(tokens) => length_divisor(f64::from(tokens), case.averages.passage_tokens),
                None => 1.0,
            };
            let l_name = length_divisor(f64::from(lengths.name_words), case.averages.name_words);
            let l_document = length_divisor(
                f64::from(lengths.file_passages),
                case.averages.file_passages,
            );
            let mut sum_w = 0.0;
            let mut sum_text = 0.0;
            let mut sum_has = 0.0;
            for &k in &order {
                let Some(weight) = w[k] else { continue };
                let row = case.counts[c * words + k];
                let p = f64::from(row.passage);
                let n_name = f64::from(row.name);
                let n_folder = f64::from(row.folder);
                let y = f64::from(row.document) / l_document;
                let x = p / l_passage
                    + cfg.name_weight * n_name / l_name
                    + cfg.folder_weight * n_folder
                    + cfg.document_weight * y;
                let has = if p + n_name + n_folder > 0.0 {
                    1.0
                } else {
                    y / (y + cfg.cover_saturation)
                };
                sum_w += weight;
                sum_text += weight * x / (x + cfg.saturation);
                sum_has += weight * has;
            }
            if sum_w > 0.0 {
                texts.push((sum_text / sum_w).powf(cfg.text_power));
                cover = cover.max(sum_has / (sum_w + sum_missing));
            } else {
                texts.push(0.0);
            }
        }
        let a = (cfg.share_min + cfg.share_slope * (1.0 - cover)).min(cfg.share_max);
        let mut candidates = Vec::new();
        for (c, &text) in texts.iter().enumerate() {
            let mut meaning = 0.0;
            let mut score = text;
            if let Some((lowest, highest, usual, meanings)) = &case.list {
                if let Meaning::InList(cosine) = meanings[c] {
                    let divisor = (highest - lowest).max(usual.unwrap_or(0.0));
                    if divisor > 0.0 {
                        meaning = cfg.meaning_height * (cosine - lowest) / divisor;
                    }
                }
                if meanings[c] != Meaning::NoVector {
                    score = a * meaning + (1.0 - a) * text;
                }
            }
            candidates.push(CandidateScore {
                text,
                meaning,
                score,
            });
        }
        Scores {
            cover,
            meaning_share: a,
            candidates,
        }
    }

    // SPEC-0010-R85
    #[test]
    fn the_score_matches_the_reference_formula() {
        let mut rng = Rng::new(85);
        for _ in 0..CASES {
            let case = random_case(&mut rng);
            let actual = case.run();
            let expected = reference(&case);
            close(actual.cover, expected.cover);
            close(actual.meaning_share, expected.meaning_share);
            assert_eq!(actual.candidates.len(), expected.candidates.len());
            for (got, want) in actual.candidates.iter().zip(&expected.candidates) {
                close(got.text, want.text);
                close(got.meaning, want.meaning);
                close(got.score, want.score);
            }
        }

        // By hand 1: two words of one weight, A has both, B one of them twice.
        // A: y = 1/1 = 1; x = 1 + 0.1 = 1.1; x/(x+0.3) = 11/14 for both words,
        //    text = (11/14)^2 = 121/196; has = 1 for both, so cover = 1 and
        //    a = min(0.8, 0.1 + 0) = 0.1.
        // B: y = 2; x = 2 + 0.2 = 2.2; 2.2/2.5 = 0.88; the other word 0;
        //    text = (0.88/2)^2 = 0.1936.
        // Meaning: divisor max(0.9 - 0.5, 0.2) = 0.4;
        //    A 0.5 * 0.1/0.4 = 0.125, B 0.5 * 0.4/0.4 = 0.5.
        let first = Case::new(
            &[RARE, RARE],
            &[
                (&[counts(1, 0, 0, 1), counts(1, 0, 0, 1)], AVERAGE),
                (&[counts(2, 0, 0, 2), counts(0, 0, 0, 0)], AVERAGE),
            ],
        )
        .with_list(
            0.5,
            0.9,
            Some(0.2),
            &[Meaning::InList(0.6), Meaning::InList(0.9)],
        )
        .run();
        close(first.cover, 1.0);
        close(first.meaning_share, 0.1);
        close(first.candidates[0].text, 121.0 / 196.0);
        close(first.candidates[0].meaning, 0.125);
        close(first.candidates[0].score, 0.1 * 0.125 + 0.9 * 121.0 / 196.0);
        close(first.candidates[1].text, 0.1936);
        close(first.candidates[1].meaning, 0.5);
        close(first.candidates[1].score, 0.1 * 0.5 + 0.9 * 0.1936);

        // By hand 2: names and folders, lengths off the average, no candidate
        // has both words.
        // w = ln((N+1)/(n+0.5)): left out 0.5 of 7 passages is n = 3.5, so
        //    ln(8/4) = ln 2; 1 of 5 files is ln(6/1.5) = ln 4. Weights 1 : 2.
        // L_passage = 0.25 + 0.75 * 200/100 = 1.75; L_name = 0.25 + 0.75 * 8/4
        //    = 1.75.
        // C: x = 1/1.75 = 4/7; x/(x+0.3) = 40/61; text = (1 * 40/61 / 3)^2;
        //    has 1 and 0, so 1/3.
        // D: x = 40/1.75 + 3 * 2 = 202/7; x/(x+0.3) = 2020/2041;
        //    text = (2 * 2020/2041 / 3)^2; has 0 and 1, so 2/3.
        // cover = 2/3; a = min(0.8, 0.1 + 3/3) = 0.8. C is outside the list
        // (meaning 0), D has no vector (score = text).
        let long = Lengths {
            passage_tokens: Some(200),
            name_words: 8,
            file_passages: 2,
        };
        let second = Case::new(
            &[
                Rarity::LeftOut { share: 0.5, of: 7 },
                Rarity::Files { with: 1, of: 5 },
            ],
            &[
                (&[counts(1, 0, 0, 0), counts(0, 0, 0, 0)], long),
                (&[counts(0, 0, 0, 0), counts(0, 1, 2, 0)], long),
            ],
        )
        .with_list(0.2, 0.4, None, &[Meaning::OutsideList, Meaning::NoVector])
        .run();
        let c = (40.0_f64 / 61.0 / 3.0).powi(2);
        let d = (2.0_f64 * 2020.0 / 2041.0 / 3.0).powi(2);
        close(second.cover, 2.0 / 3.0);
        close(second.meaning_share, 0.8);
        close(second.candidates[0].text, c);
        close(second.candidates[0].score, 0.2 * c);
        close(second.candidates[1].text, d);
        close(second.candidates[1].score, d);

        // By hand 3: a word that only other passages of the file have.
        // Both words 1 of 5 passages, so equal weights. 9 passages, average 3:
        //    L_document = 0.25 + 0.75 * 3 = 2.5. The passage has no length,
        //    so L_passage = 1.
        // Word 1: y = 1/2.5 = 0.4; x = 1 + 0.04 = 1.04; x/(x+0.3) = 52/67.
        // Word 2: y = 12/2.5 = 4.8; x = 0.48; x/(x+0.3) = 8/13;
        //    has = 4.8/6 = 0.8.
        // text = ((52/67 + 8/13)/2)^2; cover = 1.8/2 = 0.9;
        // a = 0.1 + 3 * 0.1 = 0.4; meaning = 0.5 * 0.1/0.2 = 0.25.
        let quarter = Rarity::Passages { with: 1, of: 5 };
        let mut third = Case::new(
            &[quarter, quarter],
            &[(
                &[counts(1, 0, 0, 1), counts(0, 0, 0, 12)],
                Lengths {
                    passage_tokens: None,
                    name_words: 4,
                    file_passages: 9,
                },
            )],
        )
        .with_list(0.1, 0.3, None, &[Meaning::InList(0.2)]);
        third.averages.file_passages = 3.0;
        let third = third.run();
        let text = ((52.0_f64 / 67.0 + 8.0 / 13.0) / 2.0).powi(2);
        close(third.cover, 0.9);
        close(third.meaning_share, 0.4);
        close(third.candidates[0].text, text);
        close(third.candidates[0].meaning, 0.25);
        close(third.candidates[0].score, 0.1 + 0.6 * text);
    }

    // SPEC-0010-R85
    #[test]
    fn the_weight_of_a_word_follows_the_table() {
        let ln = |ratio: f64| ratio.ln();
        close(
            weight(Rarity::Passages { with: 10, of: 100 }).expect("takes part"),
            ln(1.0 + 90.5 / 10.5),
        );
        close(
            weight(Rarity::Files { with: 1, of: 5 }).expect("takes part"),
            ln(4.0),
        );
        close(
            weight(Rarity::LeftOut {
                share: 0.1,
                of: 1000,
            })
            .expect("takes part"),
            ln(1.0 + 900.5 / 100.5),
        );
        assert_eq!(weight(Rarity::Nowhere), None);
        // Counts that contradict each other give the weight of a word that is
        // everywhere, never a negative one or NaN.
        let everywhere = weight(Rarity::Passages { with: 9, of: 9 }).expect("takes part");
        assert_eq!(
            weight(Rarity::Passages { with: 90, of: 9 }),
            Some(everywhere)
        );
        let huge = weight(Rarity::Passages {
            with: u64::MAX,
            of: u64::MAX,
        })
        .expect("takes part");
        assert!(huge > 0.0, "a word that takes part has a weight above 0");
    }

    // SPEC-0010-R85: the conditions are those of R85, no others.
    #[test]
    fn one_more_word_beats_repetition_up_to_four_words() {
        let mut rng = Rng::new(4);
        for _ in 0..CASES {
            let words = 1 + rng.below(4) as usize;
            let had = 1 + rng.below(words as u64) as usize;
            let of = 2 + rng.below(100_000);
            let with = 1 + rng.below(of);
            let rarity = vec![Rarity::Passages { with, of }; words];
            // Which words a passage has is free; only how many counts.
            let row = |rng: &mut Rng, number: usize, times: &dyn Fn(&mut Rng) -> u32| {
                let mut row = vec![Counts::default(); words];
                let first = rng.below(words as u64) as usize;
                for step in 0..number {
                    row[(first + step) % words].passage = times(rng);
                }
                row
            };
            let more = row(&mut rng, had, &|_| 1);
            let repeated = row(&mut rng, had - 1, &|rng| {
                let random = 1 + rng.below(1000) as u32;
                rng.pick(&[1, 2, random, u32::MAX])
            });
            let average = 1 + rng.below(1000) as u32;
            let lengths = Lengths {
                passage_tokens: (rng.below(2) == 0).then_some(average),
                name_words: 4,
                file_passages: 2,
            };
            let mut case = Case::new(&rarity, &[(&more, lengths), (&repeated, lengths)]);
            case.averages.passage_tokens = f64::from(average);
            let scores = case.run();
            assert!(
                scores.candidates[0].text > scores.candidates[1].text,
                "{had} of {words} words: {more:?} against {repeated:?}"
            );
        }
    }

    // SPEC-0010-R85
    #[test]
    fn more_evidence_never_lowers_a_text_score() {
        let mut rng = Rng::new(7);
        let mut checked = 0;
        while checked < CASES {
            let mut case = random_case(&mut rng);
            if case.counts.is_empty() {
                continue;
            }
            checked += 1;
            // Also the large counts, where a step is smaller than the last
            // digit of x/(x+s).
            if rng.below(2) == 0 {
                for row in &mut case.counts {
                    let large = 1_000_000 + rng.below(3_000_000_000) as u32;
                    row.passage = large;
                }
            }
            let before = case.run();
            let at = rng.below(case.counts.len() as u64) as usize;
            let random = 1 + rng.below(1000) as u32;
            let step = rng.pick(&[1, 2, random, u32::MAX]);
            let row = &mut case.counts[at];
            let field = match rng.below(4) {
                0 => &mut row.passage,
                1 => &mut row.name,
                2 => &mut row.folder,
                _ => &mut row.document,
            };
            *field = field.saturating_add(step);
            let after = case.run();
            for (old, new) in before.candidates.iter().zip(&after.candidates) {
                assert!(new.text >= old.text, "{old:?} then {new:?}: {case:?}");
            }
        }
    }

    // SPEC-0010-R85: `x / (x + half)` as written there goes down by one bit for
    // some neighbouring `x`. Steps of whole counts seldom come that close.
    #[test]
    fn a_saturated_count_never_goes_down_between_neighbouring_numbers() {
        let mut rng = Rng::new(17);
        for _ in 0..100_000 {
            let x = 10.0_f64.powf(rng.unit() * 9.0 - 3.0);
            let next = f64::from_bits(x.to_bits() + 1);
            assert!(saturate(next, 0.3) >= saturate(x, 0.3), "{x}");
        }
    }

    // SPEC-0010-R85
    #[test]
    fn the_score_does_not_depend_on_the_order_of_words() {
        let mut rng = Rng::new(11);
        for _ in 0..CASES {
            let case = random_case(&mut rng);
            let words = case.forms.len();
            let mut order: Vec<usize> = (0..words).collect();
            for k in (1..words).rev() {
                order.swap(k, rng.below(k as u64 + 1) as usize);
            }
            let mut shuffled = case.clone();
            shuffled.forms = order.iter().map(|&k| case.forms[k].clone()).collect();
            shuffled.rarity = order.iter().map(|&k| case.rarity[k]).collect();
            shuffled.counts = (0..case.lengths.len())
                .flat_map(|c| order.iter().map(move |&k| (c, k)))
                .map(|(c, k)| case.counts[c * words + k])
                .collect();
            let bits = |scores: &Scores| {
                let mut bits = vec![scores.cover.to_bits(), scores.meaning_share.to_bits()];
                for c in &scores.candidates {
                    bits.extend([c.text.to_bits(), c.meaning.to_bits(), c.score.to_bits()]);
                }
                bits
            };
            assert_eq!(bits(&case.run()), bits(&shuffled.run()), "{case:?}");
        }
    }

    // SPEC-0010-R85
    #[test]
    fn the_score_stays_between_zero_and_one() {
        const COUNT: [u32; 5] = [0, 1, 2, 1000, u32::MAX];
        const TOTAL: [u64; 5] = [0, 1, 7, u32::MAX as u64, u64::MAX];
        const AVERAGES: [f64; 5] = [0.0, f64::MIN_POSITIVE, 1.0, 512.0, f64::MAX];
        const WEIGHTS: [f64; 4] = [0.0, 0.1, 40.0, f64::MAX];
        const POSITIVE: [f64; 4] = [f64::MIN_POSITIVE, 0.3, 2.0, f64::MAX];
        const RATIOS: [f64; 5] = [0.0, 0.1, 0.5, 0.8, 1.0];
        const COSINES: [f64; 6] = [-1.0, -0.25, 0.0, 1e-300, 0.75, 1.0];
        let mut rng = Rng::new(13);
        for _ in 0..CASES {
            let mut case = random_case(&mut rng);
            for rarity in &mut case.rarity {
                let (with, of) = (rng.pick(&TOTAL), rng.pick(&TOTAL));
                *rarity = match rng.below(4) {
                    0 => Rarity::Passages { with, of },
                    1 => Rarity::Files { with, of },
                    2 => Rarity::LeftOut {
                        share: rng.pick(&RATIOS),
                        of,
                    },
                    _ => Rarity::Nowhere,
                };
            }
            for row in &mut case.counts {
                *row = counts(
                    rng.pick(&COUNT),
                    rng.pick(&COUNT),
                    rng.pick(&COUNT),
                    rng.pick(&COUNT),
                );
            }
            for lengths in &mut case.lengths {
                *lengths = Lengths {
                    passage_tokens: (rng.below(3) != 0).then(|| rng.pick(&COUNT)),
                    name_words: rng.pick(&COUNT),
                    file_passages: rng.pick(&COUNT),
                };
            }
            case.averages = Averages {
                passage_tokens: rng.pick(&AVERAGES),
                name_words: rng.pick(&AVERAGES),
                file_passages: rng.pick(&AVERAGES),
            };
            let (first, second) = (rng.pick(&RATIOS), rng.pick(&RATIOS));
            case.config = ScoreConfig {
                saturation: rng.pick(&POSITIVE),
                name_weight: rng.pick(&WEIGHTS),
                folder_weight: rng.pick(&WEIGHTS),
                document_weight: rng.pick(&WEIGHTS),
                text_power: rng.pick(&POSITIVE),
                meaning_height: rng.pick(&RATIOS),
                share_min: first.min(second),
                share_slope: rng.pick(&WEIGHTS),
                share_max: first.max(second),
                cover_saturation: rng.pick(&POSITIVE),
            };
            case.config.validate().expect("a valid configuration");
            case.b = rng.pick(&[0.0, 0.75, 1.0]);
            if case.list.is_some() {
                // Also cosines that do not fit their list.
                let meanings = (0..case.lengths.len())
                    .map(|_| match rng.below(4) {
                        0 => Meaning::NoVector,
                        1 => Meaning::OutsideList,
                        _ => Meaning::InList(rng.pick(&COSINES)),
                    })
                    .collect();
                let usual = (rng.below(2) == 0).then(|| rng.pick(&[1e-300, 0.2, 2.0]));
                case.list = Some((rng.pick(&COSINES), rng.pick(&COSINES), usual, meanings));
            }
            let scores = case.run();
            let mut all = vec![scores.cover, scores.meaning_share];
            for c in &scores.candidates {
                all.extend([c.text, c.meaning, c.score]);
            }
            assert!(
                all.iter().all(|value| (0.0..=1.0).contains(value)),
                "{scores:?}: {case:?}"
            );
        }
    }

    #[test]
    fn a_cosine_that_is_not_finite_is_refused() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for (lowest, highest, cosine) in [(bad, 0.5, 0.2), (0.1, bad, 0.2), (0.1, 0.5, bad)] {
                let case = Case::new(&[RARE], &[(&[counts(1, 0, 0, 1)], AVERAGE)]).with_list(
                    lowest,
                    highest,
                    None,
                    &[Meaning::InList(cosine)],
                );
                assert!(matches!(
                    case.try_run(),
                    Err(RankingError::NonFiniteScore { retriever: "dense" })
                ));
            }
        }
    }

    // SPEC-0010-R86
    #[test]
    fn a_file_without_a_vector_is_worth_its_text() {
        let row = [counts(1, 0, 0, 1), counts(0, 0, 0, 0)];
        let case = Case::new(&[RARE, RARE], &[(&row, AVERAGE), (&row, AVERAGE)]).with_list(
            0.1,
            0.9,
            None,
            &[Meaning::NoVector, Meaning::InList(0.9)],
        );
        let scores = case.run();
        let [without, with] = scores.candidates[..] else {
            panic!("two candidates");
        };
        assert_eq!(without.score.to_bits(), without.text.to_bits());
        assert_eq!(without.meaning, 0.0);
        assert!(without.text > 0.0);
        assert!(with.score > without.score, "the other one mixes meaning in");
    }

    // SPEC-0010-R86
    #[test]
    fn a_vector_outside_the_list_has_no_meaning() {
        let case = Case::new(
            &[RARE, RARE],
            &[(&[counts(1, 0, 0, 1), counts(0, 0, 0, 0)], AVERAGE)],
        )
        .with_list(0.1, 0.9, None, &[Meaning::OutsideList]);
        let scores = case.run();
        let only = scores.candidates[0];
        assert_eq!(only.meaning, 0.0);
        close(only.score, (1.0 - scores.meaning_share) * only.text);
        assert!(only.score < only.text);
    }

    // SPEC-0010-R86
    #[test]
    fn when_no_candidate_has_a_word_meaning_orders() {
        let none = [Counts::default(); 2];
        let case = Case::new(&[RARE, RARE], &[(&none, AVERAGE), (&none, AVERAGE)]).with_list(
            0.2,
            0.6,
            None,
            &[Meaning::InList(0.6), Meaning::InList(0.4)],
        );
        let scores = case.run();
        assert_eq!(scores.cover, 0.0);
        close(scores.meaning_share, 0.8);
        assert_eq!(scores.candidates[0].text, 0.0);
        assert_eq!(scores.candidates[1].text, 0.0);
        close(scores.candidates[0].score, 0.8 * 0.5);
        close(scores.candidates[1].score, 0.8 * 0.25);
    }

    // SPEC-0010-R86
    #[test]
    fn without_a_list_the_score_is_the_text() {
        let case = Case::new(
            &[RARE, RARE],
            &[
                (&[counts(1, 0, 0, 1), counts(0, 0, 0, 0)], AVERAGE),
                (&[counts(1, 1, 0, 1), counts(1, 0, 0, 1)], AVERAGE),
            ],
        );
        let scores = case.run();
        for c in &scores.candidates {
            assert_eq!(c.score.to_bits(), c.text.to_bits());
            assert_eq!(c.meaning, 0.0);
        }
        let concepts = case.concepts();
        let quick = text_parts(&TextInput {
            concepts: &concepts,
            counts: &case.counts,
            lengths: &case.lengths,
            averages: case.averages,
            config: &case.config,
            b: case.b,
        });
        assert_eq!(quick.cover, scores.cover);
        assert_eq!(
            quick.text,
            scores.candidates.iter().map(|c| c.text).collect::<Vec<_>>()
        );
        assert!(quick.text[1] > quick.text[0] && quick.text[0] > 0.0);
    }

    // SPEC-0010-R86
    #[test]
    fn a_word_that_no_file_has_counts_as_missing() {
        let without = Case::new(
            &[RARE, RARE],
            &[(&[counts(1, 0, 0, 1), counts(1, 0, 0, 1)], AVERAGE)],
        )
        .with_list(0.1, 0.9, None, &[Meaning::InList(0.5)])
        .run();
        let with = Case::new(
            &[RARE, RARE, Rarity::Nowhere],
            &[(
                &[counts(1, 0, 0, 1), counts(1, 0, 0, 1), Counts::default()],
                AVERAGE,
            )],
        )
        .with_list(0.1, 0.9, None, &[Meaning::InList(0.5)])
        .run();
        // The other words are worth the same, and meaning weighs more.
        close(with.candidates[0].text, without.candidates[0].text);
        close(without.cover, 1.0);
        close(without.meaning_share, 0.1);
        assert!(with.cover < 2.0 / 3.0, "it is the rarest word of the three");
        close(with.meaning_share, 0.8);
    }

    // SPEC-0010-R86
    #[test]
    fn a_stray_word_of_a_long_document_does_not_move_the_balance() {
        let share = |stray: u32, file_passages: u32| {
            let lengths = Lengths {
                file_passages,
                ..AVERAGE
            };
            let mut row = [counts(1, 0, 0, 1); 5];
            row[4] = counts(0, 0, 0, stray);
            let mut case = Case::new(&[RARE; 5], &[(&row, lengths)]);
            case.averages.file_passages = 10.0;
            case.run().meaning_share
        };
        // Four of five words: a = 0.1 + 3 * 0.2.
        let without = share(0, 1000);
        close(without, 0.7);
        assert!(without - share(1, 1000) < 0.01);
        // In a short file the same place says much more about the file.
        assert!(without - share(1, 1) > 0.3);
    }

    // SPEC-0010-R86
    #[test]
    fn a_short_list_does_not_stretch_meaning() {
        let none = [Counts::default()];
        let scores = Case::new(&[RARE], &[(&none, AVERAGE), (&none, AVERAGE)])
            .with_list(
                0.80,
                0.81,
                Some(0.2),
                &[Meaning::InList(0.80), Meaning::InList(0.81)],
            )
            .run();
        assert_eq!(scores.candidates[0].meaning, 0.0);
        close(scores.candidates[1].meaning, 0.5 * 0.01 / 0.2);
    }

    // SPEC-0010-R86
    #[test]
    fn a_model_without_the_usual_difference_scales_by_the_list() {
        let none = [Counts::default()];
        let meaning = |lowest: f64, highest: f64| {
            let scores = Case::new(&[RARE], &[(&none, AVERAGE)])
                .with_list(lowest, highest, None, &[Meaning::InList(highest)])
                .run();
            scores.candidates[0].meaning
        };
        close(meaning(0.80, 0.81), 0.5);
        // A list of one cosine: nothing to divide by.
        assert_eq!(meaning(0.80, 0.80), 0.0);
    }

    // SPEC-0010-R86: the caller says an index is missing through its counts.
    #[test]
    fn an_index_that_is_not_available_leaves_the_counts_of_the_other() {
        // No names: the average passages of a file are unknown, so the count
        // of the whole file is not divided, however long the file is.
        let mut no_names = Case::new(
            &[RARE],
            &[(
                &[counts(0, 0, 0, 3)],
                Lengths {
                    file_passages: 500,
                    ..AVERAGE
                },
            )],
        );
        no_names.averages.file_passages = 0.0;
        let text = no_names.run().candidates[0].text;
        close(text, (0.3_f64 / 0.6).powi(2));
        // No full text: names and folders alone, weighted by files.
        let no_text = Case::new(
            &[Rarity::Files { with: 1, of: 5 }],
            &[(&[counts(0, 1, 0, 0)], AVERAGE)],
        )
        .run();
        close(no_text.cover, 1.0);
        close(no_text.candidates[0].text, (40.0_f64 / 40.3).powi(2));
    }

    #[test]
    fn a_query_without_a_word_that_takes_part_has_no_text() {
        for rarity in [&[][..], &[Rarity::Nowhere][..]] {
            let row = vec![counts(1, 1, 1, 1); rarity.len()];
            let scores = Case::new(rarity, &[(&row, AVERAGE)])
                .with_list(0.1, 0.5, None, &[Meaning::InList(0.5)])
                .run();
            assert_eq!(scores.cover, 0.0);
            assert_eq!(scores.candidates[0].text, 0.0);
            close(scores.candidates[0].score, 0.8 * 0.5);
        }
    }

    /// Cost of one list at the largest size of a search. Run with
    /// `cargo test --release -p seeky-search --lib score_microbenchmark -- --ignored --nocapture`.
    #[test]
    #[ignore = "microbenchmark, run by hand (plan 2026-12-25-search-ranking S4.5)"]
    #[allow(clippy::print_stdout)]
    fn score_microbenchmark() {
        const CANDIDATES: usize = 440;
        const ROUNDS: usize = 2000;
        let mut rng = Rng::new(440);
        for words in [4, 64] {
            let row: Vec<Counts> = (0..words * CANDIDATES)
                .map(|_| {
                    let small = |rng: &mut Rng| rng.below(3) as u32;
                    counts(small(&mut rng), small(&mut rng), 0, small(&mut rng))
                })
                .collect();
            let lengths = vec![AVERAGE; CANDIDATES];
            let meanings = vec![Meaning::InList(0.5); CANDIDATES];
            let forms: Vec<String> = (0..words)
                .map(|k| format!("word{}", rng.below(1000) + k as u64))
                .collect();
            let concepts: Vec<ScoreConcept<'_>> = forms
                .iter()
                .map(|first_form| ScoreConcept {
                    first_form,
                    rarity: RARE,
                })
                .collect();
            let config = ScoreConfig::default();
            let input = TextInput {
                concepts: &concepts,
                counts: &row,
                lengths: &lengths,
                averages: Averages {
                    passage_tokens: 100.0,
                    name_words: 4.0,
                    file_passages: 2.0,
                },
                config: &config,
                b: 0.75,
            };
            let list = MeaningList {
                lowest: 0.2,
                highest: 0.8,
                usual_difference: Some(0.2),
                candidates: &meanings,
            };
            let mut samples: Vec<std::time::Duration> = (0..ROUNDS)
                .map(|_| {
                    let started = std::time::Instant::now();
                    let scores = score(std::hint::black_box(&input), Some(&list));
                    let elapsed = started.elapsed();
                    std::hint::black_box(scores).expect("finite cosines");
                    elapsed
                })
                .collect();
            samples.sort_unstable();
            println!(
                "{CANDIDATES} candidates, {words} concepts: p50 {:?}, p95 {:?}",
                samples[ROUNDS / 2],
                samples[ROUNDS * 95 / 100]
            );
        }
    }
}
