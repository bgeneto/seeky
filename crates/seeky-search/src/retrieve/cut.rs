//! The cut of one list of passages to its depth, counted in places
//! (SPEC-0010-R94, ADR-0112): equal passages share one place, and one file
//! holds a few places at most.

use crate::RankingError;
use crate::retrieve::Unanswered;
use crate::score::evidence::answered;
use seeky_core::{
    Concept, FileId, Hydration, MAX_CONCEPTS, PassageId, QueryAnalysis, RankingCandidateDepths,
    RetrieverKind, TextEvidence, UnitRef,
};
use std::cmp::Reverse;
use std::collections::HashMap;

/// What the cut knows of one unit of a list.
#[derive(Clone, Copy, Debug)]
struct Listed {
    unit: UnitRef,
    score: f32,
    /// `None` when the store does not say: the unit counts for no file.
    file: Option<FileId>,
    /// `None` makes the unit equal to none (R30).
    text_hash: Option<[u8; 32]>,
    /// The codes of the query that the passage has, one bit each.
    codes: u64,
}

/// One list after its cut.
#[derive(Debug, Default)]
pub(crate) struct CutList {
    /// The units that are kept, in the order of the list.
    pub units: Vec<UnitRef>,
    /// Their scores.
    pub scores: Vec<f32>,
    /// The place of each, from 1; empty when each has its own place.
    pub places: Vec<u32>,
    /// The units that are cut, with their scores.
    pub cut: Vec<(UnitRef, f32)>,
    /// The retriever or the depth held something back.
    pub capped: bool,
}

/// How the lists of the text and of the meaning of one search are cut.
pub(crate) struct ListCut<'a> {
    /// Places of one file; 0 switches the cut off.
    per_document: usize,
    /// The query has a quoted phrase or a strict operator (R14, R61): no file
    /// has a limit, so that the passage with the phrase is not cut.
    exact: bool,
    hydration: &'a dyn Hydration,
}

impl<'a> ListCut<'a> {
    pub(crate) fn new(
        depths: &RankingCandidateDepths,
        analysis: &QueryAnalysis,
        hydration: &'a dyn Hydration,
    ) -> Self {
        Self {
            per_document: depths.passages_per_document,
            exact: analysis.is_strict(),
            hydration,
        }
    }

    /// How many units a retriever is asked for, for a list of `depth` places.
    pub(crate) fn asked(&self, depth: usize) -> usize {
        match self.per_document {
            0 => depth,
            _ => depth.saturating_mul(2),
        }
    }

    /// Cut `hits`, which a retriever returned for [`Self::asked`], to `depth`
    /// places. `codes` has the codes of the query of each hit, or nothing. The
    /// files and the hashes of the passages are read in one call, without text.
    ///
    /// # Errors
    ///
    /// A typed store failure.
    pub(crate) fn list(
        &self,
        hits: Vec<(UnitRef, f32)>,
        codes: &[u64],
        depth: usize,
    ) -> Result<CutList, RankingError> {
        let full = depth > 0 && hits.len() >= self.asked(depth);
        if self.per_document == 0 || hits.is_empty() {
            let (units, scores) = hits.into_iter().unzip();
            return Ok(CutList {
                units,
                scores,
                capped: full,
                ..CutList::default()
            });
        }
        let units: Vec<UnitRef> = hits.iter().map(|&(unit, _)| unit).collect();
        let stored: HashMap<UnitRef, (FileId, Option<[u8; 32]>)> = self
            .hydration
            .places(&units)
            .map_err(RankingError::Store)?
            .into_iter()
            .map(|place| (place.unit, (place.file, place.text_hash)))
            .collect();
        let listed = hits
            .into_iter()
            .enumerate()
            .map(|(at, (unit, score))| {
                let stored = stored.get(&unit);
                Listed {
                    unit,
                    score,
                    file: stored.map(|&(file, _)| file),
                    text_hash: stored.and_then(|&(_, hash)| hash),
                    codes: codes.get(at).copied().unwrap_or(0),
                }
            })
            .collect();
        let per_file = (!self.exact).then_some(self.per_document);
        let mut list = cut(listed, depth, per_file);
        list.capped |= full;
        Ok(list)
    }
}

/// The codes of the query that each passage has, for the order of R88; nothing
/// for a query without a code. A count that fails is noted and gives nothing
/// (R77).
///
/// # Errors
///
/// A cancelled search.
pub(crate) fn codes_of(
    evidence: Option<&dyn TextEvidence>,
    units: &[UnitRef],
    concepts: &[Concept],
    hydration: &dyn Hydration,
    unanswered: &mut Unanswered,
) -> Result<Vec<u64>, RankingError> {
    let concepts = &concepts[..concepts.len().min(MAX_CONCEPTS)];
    let has_code = concepts.iter().any(|concept| concept.kind.is_code());
    let Some(evidence) = evidence.filter(|_| has_code) else {
        return Ok(Vec::new());
    };
    let passages: Vec<PassageId> = units.iter().filter_map(|unit| unit.passage()).collect();
    let Some(counts) = answered(
        evidence.counts(&passages, &[], hydration),
        RetrieverKind::Lexical,
        unanswered,
    )?
    else {
        return Ok(Vec::new());
    };
    let width = counts.with.len();
    Ok(counts
        .in_passages
        .chunks(width.max(1))
        .map(|row| {
            concepts
                .iter()
                .zip(row)
                .enumerate()
                .filter(|(_, (concept, places))| concept.kind.is_code() && **places > 0)
                .fold(0, |codes, (number, _)| codes | (1 << number))
        })
        .collect())
}

/// Cut a list to `depth` places. Passage by passage, in its order, with the
/// files that have more codes first (R88): one that has the text of a kept one
/// joins its place and takes none; else it is cut when its file holds
/// `per_file` places or the list holds `depth`; else it takes a place.
fn cut(mut list: Vec<Listed>, depth: usize, per_file: Option<usize>) -> CutList {
    more_codes_first(&mut list);
    let mut kept = CutList::default();
    let mut place_of_text: HashMap<[u8; 32], u32> = HashMap::new();
    let mut places_of_file: HashMap<FileId, usize> = HashMap::new();
    let mut places = 0_usize;
    for item in list {
        let shared = item
            .text_hash
            .and_then(|hash| place_of_text.get(&hash).copied());
        let place = if let Some(place) = shared {
            place
        } else {
            let file_is_full = per_file.zip(item.file).is_some_and(|(most, file)| {
                places_of_file.get(&file).is_some_and(|&held| held >= most)
            });
            if file_is_full || places >= depth {
                kept.cut.push((item.unit, item.score));
                continue;
            }
            places += 1;
            let place = u32::try_from(places).unwrap_or(u32::MAX);
            if let Some(file) = item.file {
                *places_of_file.entry(file).or_default() += 1;
            }
            if let Some(hash) = item.text_hash {
                place_of_text.insert(hash, place);
            }
            place
        };
        kept.units.push(item.unit);
        kept.scores.push(item.score);
        kept.places.push(place);
    }
    kept.capped = depth > 0 && places == depth;
    kept
}

/// The files with more codes of the query first, and in one file the passages
/// with more of them (R88). A file has the codes of its passages in the list.
/// A list without a code keeps its order.
fn more_codes_first(list: &mut [Listed]) {
    if list.iter().all(|item| item.codes == 0) {
        return;
    }
    let mut of_file: HashMap<FileId, u64> = HashMap::new();
    for item in list.iter() {
        if let Some(file) = item.file {
            *of_file.entry(file).or_default() |= item.codes;
        }
    }
    list.sort_by_key(|item| {
        let file = item
            .file
            .and_then(|file| of_file.get(&file))
            .map_or(item.codes, |&codes| codes);
        Reverse((file.count_ones(), item.codes.count_ones()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{ChunkContext, FileSet, ResolvedFilter, StoreError, UnitPlace};

    fn unit(id: i64) -> UnitRef {
        UnitRef::Passage(PassageId(id))
    }

    fn ids(units: &[UnitRef]) -> Vec<i64> {
        units.iter().map(|unit| unit.id()).collect()
    }

    fn cut_ids(list: &CutList) -> Vec<i64> {
        list.cut.iter().map(|(unit, _)| unit.id()).collect()
    }

    /// Passage `id` of `file`, with the text `text`; 0 is a passage without a
    /// hash.
    fn listed(id: i64, file: i64, text: u8) -> Listed {
        Listed {
            unit: unit(id),
            score: 1.0 / id as f32,
            file: Some(FileId(file)),
            text_hash: (text > 0).then_some([text; 32]),
            codes: 0,
        }
    }

    #[test]
    fn equal_passages_share_one_place() {
        // SPEC-0010-R94, rules 1, 3, and 4. Passage 3 has the text of passage
        // 1, and so has passage 6, which comes when the list is full.
        let list = vec![
            listed(1, 1, 1),
            listed(2, 2, 2),
            listed(3, 3, 1),
            listed(4, 4, 0),
            listed(5, 5, 0),
            listed(6, 6, 1),
        ];
        let list = cut(list, 3, Some(8));
        assert_eq!(ids(&list.units), [1, 2, 3, 4, 6]);
        assert_eq!(list.places, [1, 2, 1, 3, 1]);
        assert_eq!(cut_ids(&list), [5]);
        assert_eq!(list.scores, [1.0, 0.5, 1.0 / 3.0, 0.25, 1.0 / 6.0]);
    }

    #[test]
    fn one_document_takes_at_most_its_places() {
        // SPEC-0010-R94, rule 2; R3: 0 switches both rules off.
        let long = || {
            vec![
                listed(1, 1, 1),
                listed(2, 1, 2),
                listed(3, 1, 3),
                listed(4, 1, 0),
                // The text of a kept one: it joins, whatever its file holds.
                listed(5, 1, 1),
                listed(6, 2, 0),
                // Joining gave file 3 no place: it still has its two.
                listed(7, 3, 2),
                listed(8, 3, 0),
                listed(9, 3, 0),
                listed(10, 3, 0),
            ]
        };
        let list = cut(long(), 8, Some(2));
        assert_eq!(ids(&list.units), [1, 2, 5, 6, 7, 8, 9]);
        assert_eq!(list.places, [1, 2, 1, 3, 2, 4, 5]);
        assert_eq!(cut_ids(&list), [3, 4, 10]);

        // An exact search has no limit for one file.
        let exact = cut(long(), 8, None);
        assert_eq!(ids(&exact.units), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    }

    #[test]
    fn the_cut_takes_files_with_more_codes_first() {
        // SPEC-0010-R94 with R88: the file of passages 4 and 5 has two codes,
        // that of passage 3 has one. In each file the passage with a code
        // stands before the others.
        let with = |id, file, codes| Listed {
            codes,
            ..listed(id, file, 0)
        };
        let list = vec![
            with(1, 1, 0),
            with(2, 2, 0),
            with(3, 2, 0b01),
            with(4, 3, 0b10),
            with(5, 3, 0b01),
            with(6, 3, 0),
        ];
        let list = cut(list, 4, Some(2));
        assert_eq!(ids(&list.units), [4, 5, 3, 2]);
        assert_eq!(cut_ids(&list), [6, 1]);
    }

    /// A store that has every passage in the file of its tens, and no hash.
    struct Tens;

    impl Hydration for Tens {
        fn places(&self, units: &[UnitRef]) -> Result<Vec<UnitPlace>, StoreError> {
            Ok(units
                .iter()
                .map(|&unit| UnitPlace {
                    unit,
                    file: FileId(unit.id() / 10),
                    ordinal: 0,
                    rel_path: String::new(),
                    text_hash: None,
                })
                .collect())
        }

        fn hydrate(&self, _ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
            unreachable!("the cut reads no text")
        }

        fn hydrate_files(&self, _files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError> {
            unreachable!("the cut reads no context")
        }

        fn matching_files(&self, _filter: &ResolvedFilter) -> Result<FileSet, StoreError> {
            unreachable!("the cut reads no filter")
        }
    }

    #[test]
    fn a_list_that_was_cut_says_so() {
        // SPEC-0010-R94: the retriever returned twice its depth, or the list
        // holds its depth in places. The limit of one file says nothing.
        let rules = |per_document| ListCut {
            per_document,
            exact: false,
            hydration: &Tens,
        };
        let hits = |ids: &[i64]| ids.iter().map(|&id| (unit(id), 1.0)).collect::<Vec<_>>();
        let capped = |per_document, ids: &[i64], depth| {
            rules(per_document)
                .list(hits(ids), &[], depth)
                .expect("cut")
                .capped
        };
        // Two places of three, and one file passage cut.
        assert!(!capped(1, &[10, 11, 20], 3));
        // Three places of three.
        assert!(capped(1, &[10, 20, 30], 3));
        // Twice the depth, in one file: one place only.
        assert!(capped(1, &[10, 11, 12, 13], 2));
        assert!(!capped(1, &[10, 11, 12], 2));
        assert!(!capped(1, &[], 0));
        // Off: the depth counts passages, as before.
        assert_eq!(rules(0).asked(200), 200);
        assert_eq!(rules(8).asked(200), 400);
        assert!(capped(0, &[10, 11], 2));
        assert!(!capped(0, &[10], 2));
        assert_eq!(
            ids(&rules(0).list(hits(&[10, 11]), &[], 2).expect("cut").units),
            [10, 11]
        );
    }

    /// Time of the cut of one list of 400 passages, without its statement.
    ///
    /// Run with:
    /// `cargo test --release -p seeky-search --lib the_cut_microbenchmark -- --ignored --nocapture`
    #[test]
    #[ignore = "release microbenchmark; run explicitly with --release --ignored"]
    #[allow(clippy::print_stdout)]
    fn the_cut_microbenchmark() {
        let rules = ListCut {
            per_document: 8,
            exact: false,
            hydration: &Tens,
        };
        let hits: Vec<(UnitRef, f32)> = (0..400).map(|id| (unit(id), 1.0)).collect();
        let codes: Vec<u64> = (0..400).map(|id| u64::from(id % 7 == 0)).collect();
        for (name, codes) in [("no code", &[][..]), ("with a code", &codes[..])] {
            let mut samples: Vec<f64> = (0..201)
                .map(|_| {
                    let hits = hits.clone();
                    let started = std::time::Instant::now();
                    std::hint::black_box(rules.list(hits, codes, 200).expect("cut"));
                    started.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            samples.sort_unstable_by(f64::total_cmp);
            println!(
                "the_cut_microbenchmark: 400 passages, {name}: p50 {:.3} ms, p95 {:.3} ms",
                samples[samples.len() / 2],
                samples[samples.len() * 95 / 100]
            );
        }
    }

    /// SPEC-0010-R94 over a seeded sweep of lists.
    #[test]
    fn a_cut_keeps_its_limits_for_any_list() {
        let mut seed = 0x5eed_u64;
        let mut below = |end: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % end
        };
        for _ in 0..2_000 {
            let list: Vec<Listed> = (0..below(40))
                .map(|id| listed(id as i64 + 1, below(5) as i64, below(12) as u8))
                .collect();
            let depth = 1 + below(12) as usize;
            let per_file = (below(4) > 0).then(|| 1 + below(4) as usize);
            let result = cut(list.clone(), depth, per_file);

            // No passage is lost, and each list keeps its order.
            let mut all = ids(&result.units);
            all.extend(cut_ids(&result));
            all.sort_unstable();
            assert_eq!(
                all,
                list.iter().map(|item| item.unit.id()).collect::<Vec<_>>()
            );
            assert!(ids(&result.units).is_sorted());

            // What a plain walk of the rules says.
            let mut places: Vec<(Option<[u8; 32]>, Option<FileId>)> = Vec::new();
            let mut expected = Vec::new();
            for item in &list {
                let shared = places
                    .iter()
                    .position(|&(hash, _)| item.text_hash.is_some() && hash == item.text_hash);
                let of_file = places
                    .iter()
                    .filter(|&&(_, file)| file == item.file)
                    .count();
                let place = match shared {
                    Some(place) => place,
                    None if per_file.is_some_and(|most| of_file >= most) => continue,
                    None if places.len() >= depth => continue,
                    None => {
                        places.push((item.text_hash, item.file));
                        places.len() - 1
                    }
                };
                expected.push((item.unit.id(), place as u32 + 1));
            }
            let got: Vec<(i64, u32)> = ids(&result.units)
                .into_iter()
                .zip(result.places.iter().copied())
                .collect();
            assert_eq!(got, expected, "depth {depth}, per file {per_file:?}");
            assert_eq!(result.capped, places.len() == depth);
        }
    }
}
