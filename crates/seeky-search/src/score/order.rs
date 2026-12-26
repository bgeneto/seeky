//! The one order of passages, documents, and results (SPEC-0010-R87, R88,
//! §5.9): more codes of the query, then the score, then the keys that break a
//! tie. Nothing sorts again after it.

use crate::document::DocumentGroup;
use seeky_core::{ChunkContext, DocId, UnitPlace, UnitRef, path_quality_cmp};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

/// What orders a candidate beside its score. No hash and no number of the
/// database is in it (R89).
#[derive(Clone, Debug)]
pub(crate) struct Key {
    /// How many codes of the query the file of the candidate has (R88).
    pub codes: u32,
    modified_ns: i64,
    rel_path: String,
    path: String,
    start: i64,
    end: i64,
    ordinal: u32,
}

impl Key {
    /// The key of a candidate. Without its place, the full path and the place
    /// in the text order it.
    pub(crate) fn of(context: &ChunkContext, place: Option<&UnitPlace>, codes: u32) -> Self {
        Self {
            codes,
            modified_ns: context.modified_ns,
            rel_path: place.map_or_else(String::new, |place| place.rel_path.clone()),
            path: context.path.clone(),
            start: context.start,
            end: context.end,
            ordinal: place.map_or(0, |place| place.ordinal),
        }
    }

    /// The order of two candidates whose codes and scores are equal (R89): the
    /// newer file, the better path, the full path, then the place in the file.
    fn then(&self, other: &Self) -> Ordering {
        other
            .modified_ns
            .cmp(&self.modified_ns)
            .then_with(|| path_quality_cmp(&self.rel_path, &other.rel_path))
            .then_with(|| self.path.cmp(&other.path))
            .then_with(|| self.start.cmp(&other.start))
            .then_with(|| self.end.cmp(&other.end))
            .then_with(|| self.ordinal.cmp(&other.ordinal))
    }
}

/// The key of every candidate of one list.
#[derive(Clone, Debug, Default)]
pub(crate) struct Keys(HashMap<UnitRef, Key>);

impl Keys {
    /// Bytes that it holds, roughly.
    pub(crate) fn estimated_bytes(&self) -> usize {
        self.0
            .values()
            .map(|key| key.rel_path.len() + key.path.len() + 128)
            .sum()
    }

    pub(crate) fn insert(&mut self, unit: UnitRef, key: Key) {
        self.0.insert(unit, key);
    }

    /// The folders below the registered folder and the file name without its
    /// extension, as the reranker may read them. A candidate without its place
    /// has none.
    pub(crate) fn name(&self, unit: UnitRef) -> Option<&str> {
        let path = self.0.get(&unit)?.rel_path.as_str();
        let name = match Path::new(path).extension().and_then(OsStr::to_str) {
            Some(extension) => &path[..path.len() - extension.len() - 1],
            None => path,
        };
        Some(name).filter(|name| !name.is_empty())
    }

    pub(crate) fn codes(&self, unit: UnitRef) -> u32 {
        self.0.get(&unit).map_or(0, |key| key.codes)
    }

    /// `Less` for the candidate that stands first: a total order.
    pub(crate) fn compare(&self, left: (UnitRef, f64), right: (UnitRef, f64)) -> Ordering {
        by_codes_then_score((self.codes(left.0), left.1), (self.codes(right.0), right.1))
            .then_with(|| self.tie(left.0, right.0))
    }

    /// The order of two candidates whose codes and scores are equal (R89).
    pub(crate) fn tie(&self, left: UnitRef, right: UnitRef) -> Ordering {
        match (self.0.get(&left), self.0.get(&right)) {
            (Some(left), Some(right)) => left.then(right),
            _ => Ordering::Equal,
        }
        .then_with(|| left.cmp(&right))
    }

    /// Order the passages, best first.
    pub(crate) fn passages(&self, passages: &mut [(Arc<ChunkContext>, f64)]) {
        passages
            .sort_by(|left, right| self.compare((left.0.unit, left.1), (right.0.unit, right.1)));
    }

    /// Order the passages of each document and the documents after their best
    /// passage, which is what a document is worth (R87).
    pub(crate) fn documents(&self, documents: &mut [DocumentGroup]) {
        for document in documents.iter_mut() {
            document.candidates.sort_by(|left, right| {
                self.compare((left.unit, left.score), (right.unit, right.score))
            });
            document.score = document.candidates.first().map_or(0.0, |best| best.score);
        }
        documents.sort_by(|left, right| {
            let best = |document: &DocumentGroup| {
                document
                    .candidates
                    .first()
                    .map(|best| (best.unit, best.score))
            };
            match (best(left), best(right)) {
                (Some(left), Some(right)) => self.compare(left, right),
                (left, right) => right.is_some().cmp(&left.is_some()),
            }
        });
    }
}

/// `Less` for the one with more codes of the query, then for the higher score
/// (R88). Each is a number of codes and a score.
pub(crate) fn by_codes_then_score(left: (u32, f64), right: (u32, f64)) -> Ordering {
    right
        .0
        .cmp(&left.0)
        .then_with(|| right.1.total_cmp(&left.1))
}

/// One result for each document, in the order of the documents. It is the
/// passage that a quoted phrase chooses (R14), else the best one, and it has
/// the score of its document. The phrase moves no document.
pub(crate) fn results(
    survivors: &[(Arc<ChunkContext>, f64)],
    documents: &[DocumentGroup],
    protected_units: &HashSet<UnitRef>,
    limit: usize,
) -> Vec<(Arc<ChunkContext>, f64)> {
    let by_unit: HashMap<UnitRef, &Arc<ChunkContext>> = survivors
        .iter()
        .map(|(context, _)| (context.unit, context))
        .collect();
    documents
        .iter()
        .filter_map(|document| {
            let shown = document
                .candidates
                .iter()
                .find(|candidate| protected_units.contains(&candidate.unit))
                .or_else(|| document.candidates.first())?;
            let context = by_unit.get(&shown.unit)?;
            Some((Arc::clone(context), document.score))
        })
        .take(limit)
        .collect()
}

/// Run `diversify` on each run of documents with one number of codes, so that
/// it moves no document past one with more or fewer codes, and drops none that
/// has a code (R88). It gets the documents of a run, the places that are left
/// of `depth`, and the documents that it must keep.
pub(crate) fn within_codes(
    documents: Vec<DocumentGroup>,
    keys: &Keys,
    depth: usize,
    protected: &HashSet<DocId>,
    diversify: impl Fn(Vec<DocumentGroup>, usize, &HashSet<DocId>) -> Vec<DocumentGroup>,
) -> Vec<DocumentGroup> {
    let codes = |document: &DocumentGroup| {
        document
            .candidates
            .first()
            .map_or(0, |best| keys.codes(best.unit))
    };
    let mut kept = protected.clone();
    kept.extend(
        documents
            .iter()
            .filter(|document| codes(document) > 0)
            .map(|document| document.doc_id.clone()),
    );
    let mut ordered = Vec::with_capacity(documents.len());
    let mut rest = documents;
    while let Some(first) = rest.first() {
        let number = codes(first);
        let end = rest
            .iter()
            .position(|document| codes(document) != number)
            .unwrap_or(rest.len());
        let later = rest.split_off(end);
        let left = depth.saturating_sub(ordered.len());
        if left == 0 {
            ordered.append(&mut rest);
        } else {
            ordered.extend(diversify(rest, left, &kept));
        }
        rest = later;
    }
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Candidate;
    use seeky_core::{FileId, Modality, PassageId};

    fn unit(id: i64) -> UnitRef {
        UnitRef::Passage(PassageId(id))
    }

    /// A small linear congruential generator, so that the test is the same in
    /// every run.
    fn next(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        *state >> 33
    }

    fn passage(id: i64, doc: &str) -> ChunkContext {
        ChunkContext {
            unit: unit(id),
            doc_id: doc.to_string(),
            title: String::new(),
            path: String::new(),
            ext: String::new(),
            text: String::new(),
            page: None,
            start: id,
            end: id,
            size: 0,
            modified_ns: 0,
            modality: Modality::Text,
            partial: false,
            partial_reason: None,
            locator: None,
            doc_context: None,
        }
    }

    fn document(doc: &str, passages: &[(i64, f64)]) -> DocumentGroup {
        DocumentGroup {
            doc_id: doc.to_string(),
            candidates: passages
                .iter()
                .map(|&(id, score)| Candidate {
                    unit: unit(id),
                    doc_id: doc.to_string(),
                    score,
                    ranks: Vec::new(),
                    content_hash: None,
                })
                .collect(),
            score: passages[0].1,
            dropped: 0,
        }
    }

    /// SPEC-0010-R87, R14: a quoted phrase chooses the passage that is shown
    /// and moves no document.
    #[test]
    fn a_phrase_chooses_the_passage_and_moves_no_document() {
        let survivors = [
            (passage(1, "a").into(), 0.9),
            (passage(2, "b").into(), 0.8),
            (passage(3, "b").into(), 0.1),
        ];
        let documents = [
            document("a", &[(1, 0.9)]),
            document("b", &[(2, 0.8), (3, 0.1)]),
        ];
        let shown: Vec<(UnitRef, f64)> =
            results(&survivors, &documents, &HashSet::from([unit(3)]), 10)
                .iter()
                .map(|(context, score)| (context.unit, *score))
                .collect();
        assert_eq!(shown, [(unit(1), 0.9), (unit(3), 0.8)]);
    }

    /// SPEC-0010-R27, R87: the order of the documents and of their passages
    /// does not depend on the order in which they are given.
    #[test]
    fn document_order_is_deterministic() {
        let mut state = 23;
        for _ in 0..200 {
            let mut keys = Keys::default();
            let mut documents = Vec::new();
            for doc in 0..5 {
                let mut passages = Vec::new();
                for at in 0..3 {
                    let id = doc * 10 + at;
                    // Few values, so that documents and passages tie.
                    let score = (next(&mut state) % 3) as f64 / 2.0;
                    let codes = (next(&mut state) % 2) as u32;
                    let context = passage(id, &format!("d{doc}"));
                    keys.insert(unit(id), Key::of(&context, None, codes));
                    passages.push((id, score));
                }
                documents.push(document(&format!("d{doc}"), &passages));
            }
            let ordered = |mut documents: Vec<DocumentGroup>| {
                keys.documents(&mut documents);
                documents
                    .iter()
                    .map(|document| {
                        let units = document.candidates.iter().map(|one| one.unit);
                        (document.doc_id.clone(), units.collect::<Vec<_>>())
                    })
                    .collect::<Vec<_>>()
            };
            let first = ordered(documents.clone());
            let mut shuffled = documents;
            for document in &mut shuffled {
                document.candidates.reverse();
            }
            for at in (1..shuffled.len()).rev() {
                shuffled.swap(at, (next(&mut state) % (at as u64 + 1)) as usize);
            }
            assert_eq!(ordered(shuffled), first);
        }
    }

    /// SPEC-0010-R88: diversity moves only documents with one number of codes,
    /// and keeps every one that has a code.
    #[test]
    fn diversity_stays_within_a_number_of_codes() {
        let mut keys = Keys::default();
        for (id, codes) in [(1, 2), (2, 1), (3, 1), (4, 0), (5, 0)] {
            keys.insert(unit(id), Key::of(&passage(id, "d"), None, codes));
        }
        let documents: Vec<DocumentGroup> = [1, 2, 3, 4, 5]
            .map(|id| document(&format!("d{id}"), &[(id, 0.5)]))
            .into();
        let ordered = within_codes(documents, &keys, 10, &HashSet::new(), |mut run, _, kept| {
            assert!(run.iter().all(|document| kept.contains(&document.doc_id)
                == ["d1", "d2", "d3"].contains(&document.doc_id.as_str())));
            run.reverse();
            run
        });
        let order: Vec<&str> = ordered.iter().map(|d| d.doc_id.as_str()).collect();
        assert_eq!(order, ["d1", "d3", "d2", "d5", "d4"]);
    }

    /// SPEC-0010-R87, R88: the comparator is a total order, and the codes come
    /// before the score, whatever the other keys are.
    #[test]
    fn the_order_is_total_and_codes_come_first() {
        let mut state = 7;
        let mut keys = Keys::default();
        let mut entries = Vec::new();
        for id in 0..40 {
            let codes = (next(&mut state) % 3) as u32;
            // Few values of each key, so that there are many ties.
            let score = (next(&mut state) % 3) as f64 / 2.0;
            keys.insert(
                unit(id),
                Key {
                    codes,
                    modified_ns: (next(&mut state) % 2) as i64,
                    rel_path: format!("{}.txt", next(&mut state) % 3),
                    path: format!("{}/", next(&mut state) % 2),
                    start: (next(&mut state) % 3) as i64,
                    end: (next(&mut state) % 3) as i64,
                    ordinal: (next(&mut state) % 2) as u32,
                },
            );
            entries.push((unit(id), score));
        }
        for &left in &entries {
            for &right in &entries {
                let order = keys.compare(left, right);
                assert_eq!(order, keys.compare(right, left).reverse());
                assert_eq!(order.is_eq(), left.0 == right.0);
                if keys.codes(left.0) > keys.codes(right.0) {
                    assert_eq!(order, Ordering::Less);
                }
                if keys.codes(left.0) == keys.codes(right.0) && left.1 > right.1 {
                    assert_eq!(order, Ordering::Less);
                }
                for &third in &entries {
                    if order.is_le() && keys.compare(right, third).is_le() {
                        assert!(keys.compare(left, third).is_le());
                    }
                }
            }
        }
    }

    #[test]
    fn a_name_loses_its_extension_and_no_folder_loses_a_dot() {
        let mut keys = Keys::default();
        let paths = [
            (
                "reports/2026/budget plan.final.pdf",
                "reports/2026/budget plan.final",
            ),
            ("v1.2/notes", "v1.2/notes"),
            ("work/.env", "work/.env"),
            ("Readme.md", "Readme"),
        ];
        for (id, (path, _)) in paths.iter().enumerate() {
            let mut key = Key::of(&passage(id as i64, "a"), None, 0);
            key.rel_path = (*path).to_string();
            keys.insert(unit(id as i64), key);
        }
        for (id, (_, name)) in paths.iter().enumerate() {
            assert_eq!(keys.name(unit(id as i64)), Some(*name));
        }
        // Without its place a file has no name to read, and its full path is
        // never one.
        keys.insert(unit(9), Key::of(&passage(9, "a"), None, 0));
        assert_eq!(keys.name(unit(9)), None);
        assert_eq!(keys.name(unit(10)), None);
    }

    /// A file of the tests of R89: its modification time and its two paths.
    #[derive(Clone, Copy)]
    struct File {
        modified_ns: i64,
        rel_path: &'static str,
        path: &'static str,
        ordinal: u32,
    }

    fn file(modified_ns: i64, rel_path: &'static str, path: &'static str) -> File {
        File {
            modified_ns,
            rel_path,
            path,
            ordinal: 0,
        }
    }

    /// The places in `files` in their order, all with one number of codes and
    /// one score, when the database gives them the numbers `ids`.
    fn order_of(files: &[File], ids: &[i64]) -> Vec<usize> {
        let mut keys = Keys::default();
        for (file, &id) in files.iter().zip(ids) {
            let mut context = passage(id, &format!("{id:04}"));
            context.modified_ns = file.modified_ns;
            context.path = file.path.to_string();
            context.start = i64::from(file.ordinal);
            context.end = i64::from(file.ordinal) + 1;
            let place = UnitPlace {
                text_hash: None,
                unit: unit(id),
                file: FileId(id),
                ordinal: file.ordinal,
                rel_path: file.rel_path.to_string(),
            };
            keys.insert(unit(id), Key::of(&context, Some(&place), 0));
        }
        let mut places: Vec<usize> = (0..files.len()).collect();
        places
            .sort_by(|&left, &right| keys.compare((unit(ids[left]), 0.5), (unit(ids[right]), 0.5)));
        places
    }

    /// SPEC-0010-R89: the newer file first, whatever its path and numbers are.
    #[test]
    fn ties_prefer_the_newer_file() {
        let files = [
            file(1, "a.txt", "/a.txt"),
            file(3, "deep/er/c.txt", "/deep/er/c.txt"),
            file(2, "b.txt", "/b.txt"),
        ];
        assert_eq!(order_of(&files, &[1, 2, 3]), [1, 2, 0]);
        assert_eq!(order_of(&files, &[3, 2, 1]), [1, 2, 0]);
    }

    /// SPEC-0010-R89: of files of one time, fewer folders, then the shorter
    /// path, then its bytes, then the full path, then the place in the file.
    #[test]
    fn ties_then_prefer_the_better_path() {
        let files = [
            file(1, "a/b.txt", "/1/a/b.txt"),
            file(1, "longer.txt", "/1/longer.txt"),
            file(1, "z.txt", "/1/z.txt"),
            file(1, "y.txt", "/2/y.txt"),
            file(1, "y.txt", "/1/y.txt"),
            File {
                ordinal: 1,
                ..file(1, "y.txt", "/1/y.txt")
            },
        ];
        for ids in [[1, 2, 3, 4, 5, 6], [6, 5, 4, 3, 2, 1]] {
            assert_eq!(order_of(&files, &ids), [4, 5, 3, 2, 1, 0]);
        }
    }

    /// SPEC-0010-R89: no number of the database and no hash decides.
    #[test]
    fn the_order_does_not_change_when_ids_change() {
        const RELATIVE: [&str; 3] = ["a.txt", "bb.txt", "a/b.txt"];
        const FULL: [&str; 3] = ["/1/", "/2/", "/3/"];
        let mut state = 11;
        for _ in 0..500 {
            // No two files are equal in every key that may decide.
            let mut files: Vec<File> = Vec::new();
            while files.len() < 6 {
                let one = File {
                    modified_ns: (next(&mut state) % 2) as i64,
                    rel_path: RELATIVE[(next(&mut state) % 3) as usize],
                    path: FULL[(next(&mut state) % 3) as usize],
                    ordinal: (next(&mut state) % 2) as u32,
                };
                let same = |other: &File| {
                    (other.modified_ns, other.rel_path, other.path, other.ordinal)
                        == (one.modified_ns, one.rel_path, one.path, one.ordinal)
                };
                if !files.iter().any(same) {
                    files.push(one);
                }
            }
            let first: Vec<i64> = (1..=6).collect();
            let mut second = first.clone();
            for at in (1..second.len()).rev() {
                second.swap(at, (next(&mut state) % (at as u64 + 1)) as usize);
            }
            assert_eq!(order_of(&files, &first), order_of(&files, &second));
        }
    }
}
