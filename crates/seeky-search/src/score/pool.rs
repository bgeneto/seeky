//! The candidates of one list with the score of SPEC-0010-R85, in the order of
//! §5.9. It takes the place of the fusion: the three lists only say which
//! passages and files are candidates, and the cosines.

use super::evidence::{Evidence, answered};
use super::measure::{ScoreMeasurement, Scored};
use super::order::{Key, Keys};
use super::why::{Candidates, Why};
use super::{Meaning, MeaningList, ScoreConcept, TextInput, score};
use crate::RankingError;
use crate::document::copies::by_place;
use crate::retrieve::{SourceRanking, Unanswered};
use seeky_core::{
    ChunkContext, Concept, CosineRange, DocId, Emission, FilterReport, Hydration, MAX_CONCEPTS,
    Modality, QueryAnalysis, QueryWords, RankingConfig, Reasons, ResultScore, RetrieverKind,
    RetrieverRank, ScoreDiagnostics, SearchHit, UnitRef, VectorIndex,
};
use std::collections::HashMap;
use std::sync::Arc;

/// What the score of one list is made of.
pub(crate) struct PoolRequest<'a> {
    /// The lists of the retrievers.
    pub rankings: &'a [SourceRanking],
    /// The context of every candidate that the snapshot has.
    pub contexts: &'a HashMap<UnitRef, Arc<ChunkContext>>,
    /// Whether the request may return a candidate. One that it may not takes
    /// no part in the values of the list.
    pub keep: &'a dyn Fn(&ChunkContext) -> bool,
    pub hydration: &'a dyn Hydration,
    /// Whether the list by meaning takes part.
    pub meaning: bool,
    /// Says which candidates outside that list have a vector.
    pub vectors: Option<&'a dyn VectorIndex>,
    pub concepts: &'a [Concept],
    /// The matcher of the highlights, for the words that a limit left out.
    pub words: &'a QueryWords,
    pub config: &'a RankingConfig,
    /// The usual difference of the cosines of the model that made the query
    /// vector (R86).
    pub usual_difference: Option<f64>,
}

/// The candidates of one list, best first.
pub(crate) struct Pool {
    pub units: Vec<(UnitRef, f64)>,
    pub keys: Keys,
    pub parts: ScoreParts,
}

/// The candidates: the units of text of all lists, each once. A visual unit
/// has no text to show (ADR-0023).
pub(crate) fn candidates(rankings: &[SourceRanking]) -> Vec<UnitRef> {
    let mut units = by_place(rankings);
    units.retain(|unit| unit.modality() == Modality::Text);
    units
}

/// The place of each unit in each list that has it (R43).
pub(crate) fn ranks(rankings: &[SourceRanking]) -> HashMap<UnitRef, Vec<RetrieverRank>> {
    let mut ranks: HashMap<UnitRef, Vec<RetrieverRank>> = HashMap::new();
    for list in rankings {
        for (at, unit) in list.units.iter().enumerate() {
            let places = ranks.entry(*unit).or_default();
            if places.iter().all(|rank| rank.kind != list.tag.retriever) {
                places.push(RetrieverRank {
                    kind: list.tag.retriever,
                    rank: u32::try_from(list.place(at)).unwrap_or(u32::MAX),
                });
            }
        }
    }
    ranks
}

/// Score every candidate and order them.
///
/// # Errors
///
/// A cancelled search, a failed read of the contexts, or a cosine that is not
/// finite.
pub(crate) fn scored(
    request: &PoolRequest<'_>,
    evidence: &mut Evidence,
    unanswered: &mut Unanswered,
    measure: Option<&mut ScoreMeasurement>,
) -> Result<Pool, RankingError> {
    let units = candidates(request.rankings);
    evidence.read(&units, request.hydration, unanswered)?;
    let (kept, dropped): (Vec<&ChunkContext>, Vec<&ChunkContext>) = units
        .iter()
        .filter_map(|unit| request.contexts.get(unit).map(Arc::as_ref))
        .partition(|context| (request.keep)(context));
    let concepts = &request.concepts[..request.concepts.len().min(MAX_CONCEPTS)];
    let rows = evidence.rows(&kept, concepts, request.words);
    let score_concepts: Vec<ScoreConcept<'_>> = concepts
        .iter()
        .zip(&rows.rarity)
        .map(|(concept, &rarity)| ScoreConcept {
            first_form: concept.forms.first().unwrap_or(&concept.word),
            rarity,
        })
        .collect();

    // The cosine of each passage that the list by meaning returned, and the
    // range of those that it kept (R94).
    let mut cosines: HashMap<UnitRef, f64> = HashMap::new();
    let mut kept_cosines: Vec<f64> = Vec::new();
    for list in request.rankings {
        if !request.meaning || list.tag.retriever != RetrieverKind::Dense {
            continue;
        }
        let kept = list.units.iter().copied().zip(list.scores.iter().copied());
        kept_cosines.extend(
            kept.clone()
                .filter(|(unit, _)| unit.modality() == Modality::Text)
                .map(|(_, cosine)| f64::from(cosine)),
        );
        for (unit, cosine) in kept.chain(list.cut.iter().copied()) {
            if unit.modality() == Modality::Text {
                let best = cosines.entry(unit).or_insert(f64::from(cosine));
                *best = best.max(f64::from(cosine));
            }
        }
    }
    let range = kept_cosines
        .iter()
        .fold(None, |range: Option<CosineRange>, &cosine| {
            Some(range.map_or(
                CosineRange {
                    lowest: cosine,
                    highest: cosine,
                },
                |range| CosineRange {
                    lowest: range.lowest.min(cosine),
                    highest: range.highest.max(cosine),
                },
            ))
        });
    let meaning = match range {
        Some(_) => meanings(&kept, &cosines, request.vectors, unanswered)?,
        None => Vec::new(),
    };
    let usual_difference = request.usual_difference;
    let list = range.map(|range| MeaningList {
        lowest: range.lowest,
        highest: range.highest,
        usual_difference,
        candidates: &meaning,
    });
    let scores = score(
        &TextInput {
            concepts: &score_concepts,
            counts: &rows.counts,
            lengths: &rows.lengths,
            averages: rows.averages,
            config: &request.config.score,
            b: request.config.length.bm25_b,
        },
        list.as_ref(),
    )?;

    // The codes that a file has: a passage of it, its name, or a folder (R88).
    let mut has: HashMap<&DocId, u64> = HashMap::new();
    for (at, context) in kept.iter().enumerate() {
        let row = &rows.counts[at * concepts.len()..][..concepts.len()];
        let codes = has.entry(&context.doc_id).or_insert(0);
        for (number, (concept, count)) in concepts.iter().zip(row).enumerate() {
            let any = count.passage > 0 || count.name > 0 || count.folder > 0 || count.document > 0;
            if concept.kind.is_code() && any {
                *codes |= 1 << number;
            }
        }
    }

    let why = Why::read(
        &Candidates {
            contexts: &kept,
            rows: &rows,
            rankings: request.rankings,
            concepts: concepts.len(),
            words: request.words,
        },
        evidence,
        request.hydration,
        unanswered,
    )?;

    let mut keys = Keys::default();
    let mut parts = ScoreParts {
        why,
        cover: scores.cover,
        meaning_share: scores.meaning_share,
        meaning_list: range,
        usual_difference,
        of: HashMap::with_capacity(kept.len()),
    };
    let mut ordered = Vec::with_capacity(units.len());
    for (context, candidate) in kept.iter().zip(&scores.candidates) {
        let codes = has
            .get(&context.doc_id)
            .map_or(0, |codes| codes.count_ones());
        keys.insert(
            context.unit,
            Key::of(context, evidence.place(context.unit), codes),
        );
        parts
            .of
            .insert(context.unit, (candidate.text, candidate.meaning, codes));
        ordered.push((context.unit, candidate.score));
    }
    if let Some(measure) = measure {
        measure.scored(
            &Scored {
                contexts: &kept,
                concepts: &score_concepts,
                counts: &rows.counts,
                lengths: &rows.lengths,
                averages: rows.averages,
                meaning: &meaning,
                range: range.map(|range| (range.lowest, range.highest)),
                usual_difference,
                keys: &keys,
            },
            request.config,
        );
    }
    for context in dropped {
        keys.insert(
            context.unit,
            Key::of(context, evidence.place(context.unit), 0),
        );
        ordered.push((context.unit, 0.0));
    }
    ordered.sort_by(|&left, &right| keys.compare(left, right));
    Ok(Pool {
        units: ordered,
        keys,
        parts,
    })
}

/// What is known of the meaning of each candidate. The vector index is asked
/// once for all that the list does not have.
fn meanings(
    contexts: &[&ChunkContext],
    cosines: &HashMap<UnitRef, f64>,
    vectors: Option<&dyn VectorIndex>,
    unanswered: &mut Unanswered,
) -> Result<Vec<Meaning>, RankingError> {
    let outside: Vec<UnitRef> = contexts
        .iter()
        .map(|context| context.unit)
        .filter(|unit| unit.passage().is_some() && !cosines.contains_key(unit))
        .collect();
    let mut without: Vec<UnitRef> = Vec::new();
    if let Some(vectors) = vectors
        && !outside.is_empty()
        && let Some(Some(has)) = answered(
            vectors.has_vectors(&outside),
            RetrieverKind::Dense,
            unanswered,
        )?
    {
        without = outside
            .iter()
            .zip(has)
            .filter(|&(_, has)| !has)
            .map(|(&unit, _)| unit)
            .collect();
        without.sort_unstable();
    }
    Ok(contexts
        .iter()
        .map(|context| match cosines.get(&context.unit) {
            Some(&cosine) => Meaning::InList(cosine),
            None if context.unit.passage().is_none() => Meaning::NoVector,
            None if without.binary_search(&context.unit).is_ok() => Meaning::NoVector,
            None => Meaning::OutsideList,
        })
        .collect())
}

/// What is kept of the score of one list for what is said of its results: the
/// values for the diagnostics (R92), and why each is there.
#[derive(Clone, Debug)]
pub(crate) struct ScoreParts {
    why: Why,
    cover: f64,
    meaning_share: f64,
    meaning_list: Option<CosineRange>,
    usual_difference: Option<f64>,
    /// The text part, the meaning part, and the number of codes of each.
    of: HashMap<UnitRef, (f64, f64, u32)>,
}

impl ScoreParts {
    /// What the diagnostics say of the results of the list `emission`.
    pub(crate) fn diagnostics(
        &self,
        emission: Emission,
        hits: &[SearchHit],
        units: &[UnitRef],
    ) -> ScoreDiagnostics {
        ScoreDiagnostics {
            emission,
            cover: self.cover,
            meaning_share: self.meaning_share,
            meaning_list: self.meaning_list,
            usual_difference: self.usual_difference,
            results: hits
                .iter()
                .zip(units)
                .filter_map(|(hit, unit)| {
                    let &(text, meaning, codes) = self.of.get(unit)?;
                    Some(ResultScore {
                        doc_id: hit.doc_id.clone(),
                        passage_id: seeky_core::PassageId(hit.chunk_id),
                        text,
                        meaning,
                        codes,
                    })
                })
                .collect(),
        }
    }
}

/// What one pass keeps of its score for the diagnostics (R92): the values of
/// the list that was scored last, and one entry for each list that it ordered.
#[derive(Clone, Debug, Default)]
pub(crate) struct ScoreLog {
    parts: Option<ScoreParts>,
    pub lists: Vec<ScoreDiagnostics>,
}

impl ScoreLog {
    /// Keep the values of the list that was just scored.
    pub(crate) fn scored(&mut self, parts: ScoreParts) {
        self.parts = Some(parts);
    }

    /// The words of the query and why each of `units` is there
    /// (SPEC-0002-R79); empty before the first list is scored.
    pub(crate) fn reasons(
        &self,
        analysis: &QueryAnalysis,
        filter: Option<&FilterReport>,
        units: &[UnitRef],
    ) -> Reasons {
        self.parts
            .as_ref()
            .map(|parts| parts.why.reasons(analysis, filter, units))
            .unwrap_or_default()
    }

    /// The passages that results show in place of their own.
    pub(crate) fn shown(&self) -> Option<&HashMap<UnitRef, Arc<ChunkContext>>> {
        Some(&self.parts.as_ref()?.why.shown)
    }

    /// Note a list that the score ordered. A list of an emission that was
    /// noted before takes its place.
    pub(crate) fn note(&mut self, emission: Emission, hits: &[SearchHit], units: &[UnitRef]) {
        if let Some(parts) = &self.parts {
            self.lists.retain(|list| list.emission != emission);
            self.lists.push(parts.diagnostics(emission, hits, units));
        }
    }

    /// Bytes that it holds, roughly.
    pub(crate) fn estimated_bytes(&self) -> usize {
        let parts = self
            .parts
            .as_ref()
            .map_or(0, |parts| parts.of.len() * 48 + parts.why.estimated_bytes());
        let lists: usize = self.lists.iter().map(|list| list.results.len() * 96).sum();
        parts + lists
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{ChannelId, PassageId, RankingTag};

    fn unit(passage: i64) -> UnitRef {
        UnitRef::Passage(PassageId(passage))
    }

    fn list(retriever: RetrieverKind, passages: &[i64]) -> SourceRanking {
        SourceRanking {
            tag: RankingTag {
                retriever,
                channel: ChannelId::text(),
                modality: Modality::Text,
            },
            units: passages.iter().copied().map(unit).collect(),
            scores: Vec::new(),
            places: Vec::new(),
            cut: Vec::new(),
        }
    }

    fn places(ranks: &[RetrieverRank]) -> Vec<(RetrieverKind, u32)> {
        ranks.iter().map(|rank| (rank.kind, rank.rank)).collect()
    }

    /// SPEC-0010-R43: the union keeps for each unit its place in each list.
    #[test]
    fn fused_unit_keeps_per_retriever_ranks() {
        let lists = [
            list(RetrieverKind::Filename, &[5, 2]),
            list(RetrieverKind::Lexical, &[2, 7]),
            list(RetrieverKind::Dense, &[5]),
        ];
        let ranks = ranks(&lists);
        assert_eq!(
            places(&ranks[&unit(2)]),
            [(RetrieverKind::Filename, 2), (RetrieverKind::Lexical, 1)]
        );
        assert_eq!(
            places(&ranks[&unit(5)]),
            [(RetrieverKind::Filename, 1), (RetrieverKind::Dense, 1)]
        );
        assert_eq!(places(&ranks[&unit(7)]), [(RetrieverKind::Lexical, 2)]);
        let mut units = candidates(&lists);
        units.sort_unstable();
        assert_eq!(units, [unit(2), unit(5), unit(7)]);
    }

    /// SPEC-0010-R43.
    #[test]
    fn duplicate_unit_in_one_ranking_keeps_best_rank() {
        let lists = [list(RetrieverKind::Lexical, &[7, 8, 7])];
        assert_eq!(
            places(&ranks(&lists)[&unit(7)]),
            [(RetrieverKind::Lexical, 1)]
        );
        let mut units = candidates(&lists);
        units.sort_unstable();
        assert_eq!(units, [unit(7), unit(8)]);
    }
}
