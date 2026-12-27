//! The files with the same text are one document (SPEC-0010 §5.4, R76).
//!
//! The store says which unit stands for which. The lists of a pass are joined
//! with that answer before the pool is made, so nothing downstream knows a hidden
//! copy. The answer is kept for what each result says about the others
//! (SPEC-0002-R73).

use crate::retrieve::{Retrieval, SourceRanking};
use seeky_core::{
    CopyGroup, FileId, HitCopies, HitCopy, Hydration, SearchHit, StoreError, UnitRef,
};
use std::collections::{HashMap, HashSet};

/// The unit that stands for each asked unit; `None` leaves the unit out.
type StandIns = HashMap<UnitRef, Option<UnitRef>>;

/// The copies of one pass, by the units that stand for them.
#[derive(Clone, Debug, Default)]
pub(crate) struct CopySets {
    of_unit: HashMap<UnitRef, usize>,
    sets: Vec<CopySet>,
    /// How many retrieved files were joined into another.
    pub(crate) joined: usize,
}

#[derive(Clone, Debug)]
struct CopySet {
    others: usize,
    named: Vec<FileId>,
    /// The paths of `named`, read for the first result that needs them.
    files: Option<Vec<HitCopy>>,
}

/// The units of all lists, the best placed first; of two at one place the one
/// of the earlier list.
pub(crate) fn by_place(rankings: &[SourceRanking]) -> Vec<UnitRef> {
    let longest = rankings.iter().map(|list| list.units.len()).max();
    let mut seen = HashSet::new();
    (0..longest.unwrap_or(0))
        .flat_map(|place| {
            rankings
                .iter()
                .filter_map(move |list| list.units.get(place))
        })
        .copied()
        .filter(|&unit| seen.insert(unit))
        .collect()
}

/// A list with each unit replaced by the one that stands for it, at its best
/// place: the place in the old list and the unit, for every unit that is kept.
fn kept(units: &[UnitRef], stand_ins: &StandIns) -> Vec<(usize, UnitRef)> {
    let mut seen = HashSet::with_capacity(units.len());
    units
        .iter()
        .enumerate()
        .filter_map(|(place, unit)| {
            let stand_in = stand_ins.get(unit).copied().unwrap_or(Some(*unit))?;
            seen.insert(stand_in).then_some((place, stand_in))
        })
        .collect()
}

impl CopySets {
    /// Join every list of `retrieval` with the answer of the store. What a
    /// list says about a unit comes from the best placed one.
    pub(crate) fn join(retrieval: &mut Retrieval, groups: Vec<CopyGroup>) -> Self {
        let mut copies = Self::default();
        let mut stand_ins = StandIns::new();
        for group in groups {
            copies.joined += group.joined;
            if group.others > 0 {
                for stand_in in group.units.iter().filter_map(|&(_, stand_in)| stand_in) {
                    copies.of_unit.insert(stand_in, copies.sets.len());
                }
                copies.sets.push(CopySet {
                    others: group.others,
                    named: group.named,
                    files: None,
                });
            }
            stand_ins.extend(group.units);
        }
        if stand_ins.is_empty() {
            return copies;
        }
        for list in &mut retrieval.rankings {
            let places = kept(&list.units, &stand_ins);
            list.scores = places
                .iter()
                .filter_map(|&(place, _)| list.scores.get(place).copied())
                .collect();
            // The places that are left are numbered again from 1.
            let mut numbers = HashMap::new();
            list.places = places
                .iter()
                .filter_map(|&(place, _)| list.places.get(place))
                .map(|&old| {
                    let next = numbers.len() as u32 + 1;
                    *numbers.entry(old).or_insert(next)
                })
                .collect();
            // A cut unit that another list kept has its stand-in too.
            list.cut.retain_mut(|(unit, _)| {
                match stand_ins.get(unit).copied().unwrap_or(Some(*unit)) {
                    Some(stand_in) => {
                        *unit = stand_in;
                        true
                    }
                    None => false,
                }
            });
            list.units = places.into_iter().map(|(_, unit)| unit).collect();
        }
        for units in [
            &mut retrieval.filename,
            &mut retrieval.lexical,
            &mut retrieval.dense,
        ] {
            *units = kept(units, &stand_ins)
                .into_iter()
                .map(|(_, unit)| unit)
                .collect();
        }
        copies
    }

    /// Read the paths of the copies of these units, once for each group.
    pub(crate) fn read(
        &mut self,
        units: impl IntoIterator<Item = UnitRef>,
        hydration: &dyn Hydration,
    ) -> Result<(), StoreError> {
        for unit in units {
            let Some(&at) = self.of_unit.get(&unit) else {
                continue;
            };
            let set = &mut self.sets[at];
            if set.files.is_some() {
                continue;
            }
            let files = hydration.hydrate_files(&set.named)?;
            set.files = Some(
                files
                    .into_iter()
                    .map(|file| HitCopy {
                        doc_id: file.doc_id,
                        path: file.path,
                    })
                    .collect(),
            );
        }
        Ok(())
    }

    /// Put the copies on the hits that have some. `units` is aligned with
    /// `hits`. A stage without a store has only what was read before.
    pub(crate) fn mark(
        &mut self,
        hits: &mut [SearchHit],
        units: &[UnitRef],
        hydration: Option<&dyn Hydration>,
    ) -> Result<(), StoreError> {
        if let Some(hydration) = hydration {
            self.read(units.iter().copied(), hydration)?;
        }
        for (hit, unit) in hits.iter_mut().zip(units) {
            let Some(set) = self.of_unit.get(unit).map(|&at| &self.sets[at]) else {
                continue;
            };
            hit.copies = Some(HitCopies {
                count: set.others,
                files: set.files.clone().unwrap_or_default(),
            });
        }
        Ok(())
    }

    /// A conservative size of what is retained, in bytes.
    pub(crate) fn estimated_bytes(&self) -> usize {
        self.of_unit.len() * 32
            + self
                .sets
                .iter()
                .flat_map(|set| set.files.iter().flatten())
                .map(|file| file.doc_id.len() + file.path.len() + 48)
                .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::PassageId;

    fn unit(id: i64) -> UnitRef {
        UnitRef::Passage(PassageId(id))
    }

    #[test]
    fn exact_duplicates_collapse_to_one_result() {
        // SPEC-0010-R28, R76: the copies of a document are one unit, at the
        // best place of any of them; a unit without an equal passage is left
        // out.
        let stand_ins = StandIns::from([
            (unit(2), Some(unit(1))),
            (unit(1), Some(unit(1))),
            (unit(3), None),
        ]);

        let places = kept(&[unit(2), unit(3), unit(4), unit(1)], &stand_ins);

        assert_eq!(places, [(0, unit(1)), (2, unit(4))]);
    }

    #[test]
    fn a_join_keeps_the_shared_places_and_the_cut_units() {
        // SPEC-0010-R76, R94: the ranks stay numbers of places without a gap,
        // and a unit that a cut took out of a list has its stand-in too.
        let mut retrieval = Retrieval {
            rankings: vec![SourceRanking {
                tag: seeky_core::RankingTag {
                    retriever: seeky_core::RetrieverKind::Dense,
                    channel: seeky_core::ChannelId::text(),
                    modality: seeky_core::Modality::Text,
                },
                units: [10, 11, 12, 13].map(unit).to_vec(),
                scores: vec![0.9, 0.8, 0.7, 0.6],
                places: vec![1, 2, 1, 3],
                cut: vec![(unit(14), 0.5), (unit(15), 0.4)],
            }],
            lexical: Vec::new(),
            dense: Vec::new(),
            filename: Vec::new(),
            by_start: Vec::new(),
            candidate_cap_reached: false,
            timings: Default::default(),
            unanswered: Default::default(),
            answered: true,
            evidence: Default::default(),
        };
        let group = CopyGroup {
            units: vec![
                (unit(10), Some(unit(20))),
                (unit(11), None),
                (unit(14), Some(unit(24))),
                (unit(15), None),
            ],
            others: 0,
            named: Vec::new(),
            joined: 1,
        };

        CopySets::join(&mut retrieval, vec![group]);

        let list = &retrieval.rankings[0];
        assert_eq!(list.units, [20, 12, 13].map(unit));
        assert_eq!(list.places, [1, 1, 2]);
        assert_eq!(list.cut, [(unit(24), 0.5)]);
    }

    #[test]
    fn units_are_asked_in_the_order_of_their_best_place() {
        // SPEC-0010-R76: the shown file must have the passage of the best
        // placed unit.
        let list = |ids: &[i64]| SourceRanking {
            tag: seeky_core::RankingTag {
                retriever: seeky_core::RetrieverKind::Lexical,
                channel: seeky_core::ChannelId::text(),
                modality: seeky_core::Modality::Text,
            },
            units: ids.iter().map(|&id| unit(id)).collect(),
            scores: Vec::new(),
            places: Vec::new(),
            cut: Vec::new(),
        };

        let asked = by_place(&[list(&[5]), list(&[1, 2, 5]), list(&[3, 4])]);

        assert_eq!(asked, [unit(5), unit(1), unit(3), unit(2), unit(4)]);
    }
}
