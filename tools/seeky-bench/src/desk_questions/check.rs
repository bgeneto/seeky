//! The second pass: the target must be the only answer (SPEC-0004-R31). Every
//! wording of every candidate is checked against all files. A wording is
//! looked up by the rarest of its words.

use super::census::{self, Census};
use super::kinds::{Rule, Variant};
use super::select::Candidate;
use super::words::{self, HashKeyMap, key, mix};
use super::{DeskFile, DeskSource};
use crate::Result;
use std::collections::BTreeMap;

/// Which words are searched for, and which candidates a word leads to.
#[derive(Default)]
struct Lookup {
    ids: HashKeyMap<u32>,
    /// Candidates to check in one name or passage.
    by_place: Vec<Vec<u32>>,
    /// Candidates to check against a whole file.
    by_file: Vec<Vec<u32>>,
    /// The ids of the slots of each candidate.
    slots: Vec<Vec<[u32; 2]>>,
}

impl Lookup {
    fn new(census: &Census, candidates: &[Candidate]) -> Self {
        let mut lookup = Self::default();
        for (at, candidate) in candidates.iter().enumerate() {
            let at = at as u32;
            let slots: Vec<[u32; 2]> = candidate
                .draft
                .slots
                .iter()
                .map(|slot| slot.0.map(|word| lookup.id(word)))
                .collect();
            for variant in &candidate.draft.variants {
                // The two parts of a `Spread` wording can stand in two places,
                // so each part is looked up. The detail of the other rules is
                // empty.
                let detail = candidate.draft.detail;
                for part in [variant.mask & !detail, variant.mask & detail] {
                    let rarest = candidate
                        .draft
                        .slots
                        .iter()
                        .zip(&slots)
                        .enumerate()
                        .filter(|(slot, _)| has(part, *slot))
                        .min_by_key(|(_, (slot, _))| {
                            let [word, other] = slot.0;
                            let second = if other == word {
                                0
                            } else {
                                census.families_with(other)
                            };
                            u64::from(census.families_with(word)) + u64::from(second)
                        });
                    let Some((_, (_, ids))) = rarest else {
                        continue;
                    };
                    let lists = if candidate.draft.rule == Rule::File {
                        &mut lookup.by_file
                    } else {
                        &mut lookup.by_place
                    };
                    for id in ids {
                        let list = &mut lists[*id as usize];
                        if list.last() != Some(&at) {
                            list.push(at);
                        }
                    }
                }
            }
            lookup.slots.push(slots);
        }
        lookup
    }

    fn id(&mut self, word: u64) -> u32 {
        let next = self.ids.len() as u32;
        let id = *self.ids.entry(word).or_insert(next);
        if id == next {
            self.by_place.push(Vec::new());
            self.by_file.push(Vec::new());
        }
        id
    }
}

const fn has(mask: u32, slot: usize) -> bool {
    slot < 32 && mask & (1 << slot) != 0
}

/// The searched words of one name, passage, or file.
struct Marks {
    stamps: Vec<u32>,
    now: u32,
    present: Vec<u32>,
}

impl Marks {
    fn new(words: usize) -> Self {
        Self {
            stamps: vec![0; words],
            now: 1,
            present: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.now += 1;
        self.present.clear();
    }

    fn add(&mut self, id: u32) {
        let stamp = &mut self.stamps[id as usize];
        if *stamp != self.now {
            *stamp = self.now;
            self.present.push(id);
        }
    }

    /// Whether every slot of the mask is here.
    fn all_of(&self, mask: u32, slots: &[[u32; 2]]) -> bool {
        slots.iter().enumerate().all(|(slot, ids)| {
            !has(mask, slot) || ids.iter().any(|id| self.stamps[*id as usize] == self.now)
        })
    }
}

/// Where words stand together.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Place {
    Passage,
    /// The name of a file.
    Name,
    /// The folders and the name of a file together. Only the words of the name
    /// or title of a `Rule::Spread` wording are looked for there.
    Path,
}

/// Note which parts of a `Rule::Spread` wording stand together here, and drop
/// it when the file has both: in one place, or in two.
fn two_places(
    variant: &mut Variant,
    detail: u32,
    slots: &[[u32; 2]],
    here: &Marks,
    place: Place,
    file: u32,
) {
    let known = variant.mask & !detail;
    match place {
        Place::Passage => {
            if here.all_of(known, slots) {
                variant.parts[0] = file;
            }
            if here.all_of(variant.mask & detail, slots) {
                variant.parts[1] = file;
            }
        }
        Place::Path => {
            if here.all_of(known, slots) {
                variant.parts[0] = file;
            }
        }
        Place::Name => variant.alive &= !here.all_of(variant.mask, slots),
    }
    variant.alive &= variant.parts != [file; 2];
}

struct Checker<'a> {
    census: &'a Census,
    candidates: &'a mut [Candidate],
    lookup: Lookup,
    place: Marks,
    file: Marks,
    /// Wordings with a minus that met their two words in the file read now.
    met: Vec<(u32, usize)>,
}

impl Checker<'_> {
    fn read(&mut self, file: &DeskFile<'_>) {
        self.file.clear();
        for word in census::folder_keys(file.folders) {
            if let Some(id) = self.lookup.ids.get(&word) {
                self.file.add(*id);
            }
        }
        for passage in file.passages {
            self.place(
                file,
                passage,
                words::words(passage).map(key),
                Place::Passage,
            );
        }
        // The name comes last: it gives words for a minus only where no passage
        // has the two words.
        let name = census::name_keys(file.stem);
        self.place(file, file.stem, name.iter().copied(), Place::Name);
        let path = census::folder_keys(file.folders).into_iter().chain(name);
        self.place(file, "", path, Place::Path);
        self.whole_file(file);
        self.close_minus();
    }

    /// Check one place: a passage, a name, or a name with its folders.
    fn place(
        &mut self,
        file: &DeskFile<'_>,
        text: &str,
        keys: impl Iterator<Item = u64>,
        place: Place,
    ) {
        let is_passage = place == Place::Passage;
        self.place.clear();
        for word in keys {
            if let Some(id) = self.lookup.ids.get(&word) {
                self.place.add(*id);
                self.file.add(*id);
            }
        }
        for id in &self.place.present {
            // A candidate that lost every wording is not looked at again: the
            // common words lead to many candidates, in many passages.
            self.lookup.by_place[*id as usize].retain(|&at| {
                let candidate = &mut self.candidates[at as usize];
                let rule = candidate.draft.rule;
                if candidate.own.binary_search(&file.family).is_ok()
                    || (place == Place::Path && rule != Rule::Spread)
                {
                    return true;
                }
                let slots = &self.lookup.slots[at as usize];
                let mut open = false;
                for (wording, variant) in candidate.draft.variants.iter_mut().enumerate() {
                    if variant.alive && rule == Rule::Spread {
                        let detail = candidate.draft.detail;
                        two_places(variant, detail, slots, &self.place, place, self.file.now);
                    } else if variant.alive && self.place.all_of(variant.mask, slots) {
                        match rule {
                            Rule::Family | Rule::Spread | Rule::File => variant.alive = false,
                            Rule::Extension => {
                                if file.extension == &*candidate.extension {
                                    variant.alive = false;
                                } else {
                                    variant.elsewhere |= is_passage;
                                }
                            }
                            Rule::Minus => {
                                variant.elsewhere |= is_passage;
                                if let Some(minus) = &mut variant.minus {
                                    let first = minus.pending.is_empty();
                                    if first {
                                        self.met.push((at, wording));
                                    }
                                    if first || is_passage {
                                        for word in words::words(text) {
                                            let word_key = key(word);
                                            if self.census.is_known_word(word)
                                                && !minus.target.contains(&word_key)
                                            {
                                                keep_spelling(&mut minus.pending, word_key, word);
                                            }
                                        }
                                    }
                                    // No word to leave this file out.
                                    if minus.pending.is_empty() {
                                        variant.alive = false;
                                    }
                                }
                            }
                        }
                    }
                    open |= variant.alive;
                }
                open
            });
        }
    }

    fn whole_file(&mut self, file: &DeskFile<'_>) {
        for id in &self.file.present {
            for &at in &self.lookup.by_file[*id as usize] {
                let candidate = &mut self.candidates[at as usize];
                // Only for a question of one file: a copy of its target is a
                // rival too.
                if candidate.number == file.number {
                    continue;
                }
                let slots = &self.lookup.slots[at as usize];
                for variant in &mut candidate.draft.variants {
                    if self.file.all_of(variant.mask, slots) {
                        variant.alive = false;
                    }
                }
            }
        }
    }

    /// The word after the minus must be in every file that has the two words.
    fn close_minus(&mut self) {
        for (at, wording) in self.met.drain(..) {
            let variant = &mut self.candidates[at as usize].draft.variants[wording];
            let Some(minus) = &mut variant.minus else {
                continue;
            };
            let mut here = std::mem::take(&mut minus.pending);
            if let Some(options) = minus.options.take() {
                // The spelling must not depend on the order of the files.
                for (word, spelling) in &mut here {
                    if let Some(seen) = options.get(word).filter(|seen| *seen < spelling) {
                        spelling.clone_from(seen);
                    }
                }
                here.retain(|word, _| options.contains_key(word));
            }
            variant.alive &= !here.is_empty();
            minus.options = Some(here);
        }
    }
}

fn keep_spelling(words: &mut BTreeMap<u64, String>, word: u64, spelling: &str) {
    let spelling = spelling.to_lowercase();
    words
        .entry(word)
        .and_modify(|seen| {
            if spelling < *seen {
                seen.clone_from(&spelling);
            }
        })
        .or_insert(spelling);
}

pub(super) fn check(
    source: &dyn DeskSource,
    census: &Census,
    candidates: &mut [Candidate],
    seed: u64,
) -> Result<()> {
    let lookup = Lookup::new(census, candidates);
    let count = lookup.ids.len();
    let mut checker = Checker {
        census,
        candidates,
        lookup,
        place: Marks::new(count),
        file: Marks::new(count),
        met: Vec::new(),
    };
    source.visit(&mut |file| checker.read(file))?;
    for candidate in checker.candidates {
        let rule = candidate.draft.rule;
        for variant in &mut candidate.draft.variants {
            match rule {
                Rule::Family | Rule::Spread | Rule::File => {}
                // Without such a file the filter would not be needed.
                Rule::Extension => variant.alive &= variant.elsewhere,
                Rule::Minus => {
                    // Another family has the three words in one passage.
                    variant.alive &= variant.elsewhere;
                    let word = variant.minus.take().and_then(|minus| {
                        minus
                            .options?
                            .into_iter()
                            .min_by_key(|(word, _)| mix(seed ^ *word))
                    });
                    match word.filter(|_| variant.alive) {
                        Some((_, word)) => {
                            variant.text = format!("{} -{word}", variant.text);
                        }
                        None => variant.alive = false,
                    }
                }
            }
        }
    }
    Ok(())
}
