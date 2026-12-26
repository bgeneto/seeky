//! The words of a query in a text: the marks, and the one matcher that finds
//! them (ADR-0109 decision 10, SPEC-0002-R76, SPEC-0010-R78).
//!
//! The snippet, the term coverage of a document, the diversity of the results,
//! and the previews of PDF and HTML use this matcher. Markdown and Office use a
//! second one in TypeScript. Both pass `tests/fixtures/marks.json`.

use crate::is_combining_mark;
use crate::normalize::push_folded_char;
use crate::{Concept, MAX_CONCEPTS};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// The most marks of one list.
pub const MAX_MARKS: usize = 64;

/// The most characters of one mark; a longer one is left out.
pub const MAX_MARK_CHARS: usize = 64;

/// One word, or several words in a row, to mark in a text.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// Folded text, with one space between words in a row. Text of the query:
    /// never logged.
    pub text: String,
    /// Whether the last word is only the start of a word.
    pub start: bool,
}

/// The text of the query stays out of logs (SPEC-0017).
impl fmt::Debug for Mark {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Mark")
            .field("text_len", &self.text.len())
            .field("start", &self.start)
            .finish()
    }
}

/// The words of one query, ready to be found in any number of texts
/// (SPEC-0010-R78).
#[derive(Clone)]
pub struct QueryWords {
    marks: Vec<Mark>,
    marker: Marker,
    /// The folded forms, to tell whether a text says one as it is.
    forms: HashSet<Vec<char>>,
    concepts: usize,
}

impl QueryWords {
    /// `by_start` says for each concept whether the text index searched the
    /// start of its word. That counts for the word itself, the first form, and
    /// for every form of a code (SPEC-0010-R82).
    #[must_use]
    pub fn new(concepts: &[Concept], by_start: &[bool]) -> Self {
        let mut words = Self {
            marks: Vec::new(),
            marker: Marker::default(),
            forms: HashSet::new(),
            concepts: concepts.len().min(MAX_CONCEPTS),
        };
        for (place, concept) in concepts.iter().take(MAX_CONCEPTS).enumerate() {
            let started = by_start.get(place).copied().unwrap_or(false);
            for (number, text) in concept.forms.iter().enumerate() {
                let start = started && (number == 0 || concept.kind.is_code());
                let chars: Vec<char> = text.chars().collect();
                words.marker.add(&chars, start, 1 << place);
                // The limits are those of a list, not of the matcher.
                if chars.len() <= MAX_MARK_CHARS {
                    if let Some(known) = words.marks.iter_mut().find(|mark| mark.text == *text) {
                        known.start |= start;
                    } else if words.marks.len() < MAX_MARKS {
                        words.marks.push(Mark {
                            text: text.clone(),
                            start,
                        });
                    }
                }
                words.forms.insert(chars);
            }
        }
        words
    }

    /// The words to mark, for the update: the forms of the concepts in the
    /// order of the query, each once, at most [`MAX_MARKS`] of at most
    /// [`MAX_MARK_CHARS`] characters (SPEC-0002-R76).
    #[must_use]
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// How many concepts the query has, at most [`MAX_CONCEPTS`].
    #[must_use]
    pub const fn concepts(&self) -> usize {
        self.concepts
    }

    /// [`Marker::ranges`] of every form, without a limit.
    #[must_use]
    pub fn ranges(&self, chars: &[char]) -> Vec<(usize, usize)> {
        self.marker.ranges(chars, usize::MAX)
    }

    /// Whether the text is one of the forms, letter for letter.
    #[must_use]
    pub fn is_form(&self, chars: &[char]) -> bool {
        self.forms.contains(chars)
    }

    /// Call `found(concept, first_char, end_char)` for every place of every
    /// concept, in the order of the text. Two forms of one concept that begin
    /// at the same word are one place, the longer one. A form of two concepts
    /// is a place of each.
    pub fn each(&self, chars: &[char], found: &mut dyn FnMut(usize, usize, usize)) {
        self.marker.scan(chars, &mut |start, hits| {
            hits.sort_unstable_by_key(|hit| std::cmp::Reverse(hit.0));
            let mut seen = 0_u64;
            for &(end, concepts) in hits.iter() {
                let mut new = concepts & !seen;
                seen |= concepts;
                while new != 0 {
                    found(new.trailing_zeros() as usize, start, end);
                    new &= new - 1;
                }
            }
            true
        });
    }

    /// The concepts that the text has, one bit for each.
    #[must_use]
    pub fn concepts_in(&self, text: &str) -> u64 {
        let chars: Vec<char> = text.chars().collect();
        let mut concepts = 0;
        self.each(&chars, &mut |concept, _, _| concepts |= 1 << concept);
        concepts
    }
}

/// The text of the query stays out of logs (SPEC-0017).
impl fmt::Debug for QueryWords {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("QueryWords")
            .field("concepts", &self.concepts)
            .field("forms", &self.forms.len())
            .finish()
    }
}

/// A list of marks, ready to be searched in any number of texts.
///
/// A word is a run of letters and digits with its combining marks, compared
/// folded. In a script without spaces each character stands for itself, so a
/// mark is found inside a run (SPEC-0011-R12).
///
/// One pass over a text costs about the same for any number of marks: they are
/// found by the word of the text.
#[derive(Clone, Default)]
pub struct Marker {
    /// Marks by their first word, which the text has to say whole.
    by_first_word: HashMap<Vec<char>, Vec<Pattern>>,
    /// Marks of one word that is only the start of a word, with their concepts.
    starts: HashMap<Vec<char>, u64>,
    /// The lengths of `starts`, each once.
    start_lengths: Vec<usize>,
}

/// The words of one mark after the first one.
#[derive(Clone)]
struct Pattern {
    rest: Vec<PatternWord>,
    start: bool,
    /// The concepts of a query that have this mark, one bit for each.
    concepts: u64,
}

#[derive(Clone, Eq, PartialEq)]
struct PatternWord {
    folded: Vec<char>,
    /// Nothing stands between this word and the one before it.
    joined: bool,
}

/// What [`Marker::scan`] calls: the first character of the marks that begin at
/// one word, and for each its end and its concepts.
type Found<'a> = dyn FnMut(usize, &mut [(usize, u64)]) -> bool + 'a;

/// One word of a text.
struct Word {
    /// Its characters in the text.
    start: usize,
    end: usize,
    /// Its characters in the folded text.
    from: usize,
    to: usize,
    /// A character of a script without spaces.
    alone: bool,
}

/// The words of `chars`, and their folded characters in one buffer.
fn words(chars: &[char]) -> (Vec<Word>, Vec<char>) {
    let mut words: Vec<Word> = Vec::new();
    let mut folded = Vec::with_capacity(chars.len());
    for (at, &character) in chars.iter().enumerate() {
        if is_combining_mark(character) {
            if let Some(word) = words.last_mut()
                && word.end == at
            {
                word.end += 1;
            }
            continue;
        }
        if !character.is_alphanumeric() {
            continue;
        }
        let alone = is_unspaced(character) && !character.is_numeric();
        let goes_on = !alone && words.last().is_some_and(|w| w.end == at && !w.alone);
        if !goes_on {
            words.push(Word {
                start: at,
                end: at,
                from: folded.len(),
                to: folded.len(),
                alone,
            });
        }
        if character.is_ascii() {
            folded.push(character.to_ascii_lowercase());
        } else {
            push_folded_char(character, &mut |mapped| {
                if !is_combining_mark(mapped) {
                    folded.push(mapped);
                }
            });
        }
        if let Some(word) = words.last_mut() {
            word.end = at + 1;
            word.to = folded.len();
        }
    }
    (words, folded)
}

/// Whether a character belongs to a script that puts no spaces between words.
const fn is_unspaced(character: char) -> bool {
    matches!(
        character as u32,
        0x0E00..=0x0EFF // Thai, Lao
            | 0x0F00..=0x0FFF // Tibetan
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x3005..=0x3006 // ideographic iteration and closing marks
            | 0x3040..=0x30FF // kana
            | 0x31F0..=0x31FF // kana extensions
            | 0x3400..=0x4DBF // CJK extension A
            | 0x4E00..=0x9FFF // CJK unified
            | 0xF900..=0xFAFF // CJK compatibility
            | 0xFF66..=0xFF9F // half-width kana
            | 0x20000..=0x3FFFF // CJK extensions B and later
    )
}

impl Marker {
    /// Read the marks. A mark without a word, or longer than
    /// [`MAX_MARK_CHARS`], is left out. A caller that takes marks from outside
    /// passes at most [`MAX_MARKS`] of them.
    #[must_use]
    pub fn new(marks: &[Mark]) -> Self {
        let mut marker = Self::default();
        for mark in marks {
            let chars: Vec<char> = mark.text.chars().take(MAX_MARK_CHARS + 1).collect();
            if chars.len() <= MAX_MARK_CHARS {
                marker.add(&chars, mark.start, 0);
            }
        }
        marker
    }

    fn add(&mut self, chars: &[char], start: bool, concepts: u64) {
        let (found, folded) = words(chars);
        let text = |word: &Word| folded[word.from..word.to].to_vec();
        let Some((first, others)) = found.split_first() else {
            return;
        };
        if others.is_empty() && start {
            let first = text(first);
            if !self.start_lengths.contains(&first.len()) {
                self.start_lengths.push(first.len());
            }
            *self.starts.entry(first).or_default() |= concepts;
            return;
        }
        let mut before = first.end;
        let rest: Vec<PatternWord> = others
            .iter()
            .map(|word| {
                let joined = word.start == before;
                before = word.end;
                PatternWord {
                    folded: text(word),
                    joined,
                }
            })
            .collect();
        let patterns = self.by_first_word.entry(text(first)).or_default();
        if let Some(known) = patterns
            .iter_mut()
            .find(|known| known.start == start && known.rest == rest)
        {
            known.concepts |= concepts;
        } else {
            patterns.push(Pattern {
                rest,
                start,
                concepts,
            });
        }
    }

    /// Call `found` once for each word of the text at which marks begin, in the
    /// order of the text, with the end and the concepts of each of these marks.
    /// It stops when `found` returns `false`.
    fn scan(&self, chars: &[char], found: &mut Found<'_>) {
        if self.by_first_word.is_empty() && self.starts.is_empty() {
            return;
        }
        let (words, folded) = words(chars);
        let text = |word: &Word| &folded[word.from..word.to];
        let mut hits: Vec<(usize, u64)> = Vec::new();
        for (at, first) in words.iter().enumerate() {
            hits.clear();
            for &length in &self.start_lengths {
                if let Some(&concepts) = text(first)
                    .get(..length)
                    .and_then(|start| self.starts.get(start))
                {
                    hits.push((first.end, concepts));
                }
            }
            for pattern in self.by_first_word.get(text(first)).into_iter().flatten() {
                let Some(run) = words.get(at..=at + pattern.rest.len()) else {
                    continue;
                };
                let matches = pattern.rest.iter().enumerate().all(|(n, wanted)| {
                    let (before, word) = (&run[n], &run[n + 1]);
                    let is_start = pattern.start && n + 1 == pattern.rest.len() && !word.alone;
                    (!wanted.joined || before.end == word.start)
                        && if is_start {
                            text(word).starts_with(&wanted.folded)
                        } else {
                            text(word) == wanted.folded
                        }
                });
                if matches && let Some(last) = run.last() {
                    hits.push((last.end, pattern.concepts));
                }
            }
            if !hits.is_empty() && !found(first.start, &mut hits) {
                return;
            }
        }
    }

    /// The half-open character ranges of all marks in `chars`: sorted, joined
    /// where they overlap or touch, at most `max` of them.
    #[must_use]
    pub fn ranges(&self, chars: &[char], max: usize) -> Vec<(usize, usize)> {
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        if max == 0 {
            return ranges;
        }
        self.scan(chars, &mut |start, hits| {
            let Some(end) = hits.iter().map(|hit| hit.0).max() else {
                return true;
            };
            if let Some(last) = ranges.last_mut()
                && start <= last.1
            {
                last.1 = last.1.max(end);
            } else if ranges.len() < max {
                ranges.push((start, end));
            } else {
                return false;
            }
            true
        });
        ranges
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConceptKind, WordStart};

    #[derive(Deserialize)]
    struct Example {
        name: String,
        marks: Vec<Mark>,
        text: Option<String>,
        /// The text nodes of a preview, each matched by itself.
        parts: Option<Vec<String>>,
        marked: Vec<String>,
    }

    fn marked(marker: &Marker, text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        marker
            .ranges(&chars, usize::MAX)
            .into_iter()
            .map(|(start, end)| chars[start..end].iter().collect())
            .collect()
    }

    fn mark(text: &str) -> Mark {
        Mark {
            text: text.into(),
            start: false,
        }
    }

    #[test]
    fn marks_follow_the_shared_examples() {
        // SPEC-0002-R76.
        let examples: Vec<Example> =
            serde_json::from_str(include_str!("../tests/fixtures/marks.json")).expect("examples");
        assert!(!examples.is_empty());
        for example in examples {
            let marker = Marker::new(&example.marks);
            let parts = example
                .parts
                .unwrap_or_else(|| vec![example.text.expect("a text or its parts")]);
            let found: Vec<String> = parts
                .iter()
                .flat_map(|part| marked(&marker, part))
                .collect();
            assert_eq!(found, example.marked, "{}", example.name);
        }
    }

    #[test]
    fn the_matcher_keeps_its_limits() {
        // SPEC-0002-R76: marks of at most 64 characters. The callers that take
        // a list from outside cut it to 64 marks; the matcher reads them all.
        let mut marks: Vec<Mark> = (0..MAX_MARKS).map(|n| mark(&format!("w{n}"))).collect();
        marks.push(mark("beyond"));
        assert_eq!(
            marked(&Marker::new(&marks), "w63 beyond"),
            vec!["w63".to_string(), "beyond".to_string()]
        );

        let longest = "a".repeat(MAX_MARK_CHARS);
        let longer = "b".repeat(MAX_MARK_CHARS + 1);
        let marker = Marker::new(&[mark(&longest), mark(&longer)]);
        assert_eq!(
            marked(&marker, &format!("{longest} {longer}")),
            vec![longest]
        );

        let chars: Vec<char> = "x x x".chars().collect();
        let marker = Marker::new(&[mark("x")]);
        assert_eq!(marker.ranges(&chars, 2), vec![(0, 1), (2, 3)]);
        assert!(marker.ranges(&chars, 0).is_empty());
    }

    fn concept(forms: &[&str], kind: ConceptKind) -> Concept {
        Concept {
            word: forms[0].into(),
            forms: forms.iter().map(|form| (*form).to_string()).collect(),
            kind,
            start: WordStart::WhenAlone,
        }
    }

    fn shown(marks: &[Mark]) -> Vec<(&str, bool)> {
        marks
            .iter()
            .map(|mark| (mark.text.as_str(), mark.start))
            .collect()
    }

    fn places(words: &QueryWords, text: &str) -> Vec<(usize, String)> {
        let chars: Vec<char> = text.chars().collect();
        let mut places = Vec::new();
        words.each(&chars, &mut |concept, start, end| {
            places.push((concept, chars[start..end].iter().collect()));
        });
        places
    }

    #[test]
    fn marks_are_the_forms_in_the_order_of_the_query() {
        // SPEC-0002-R76.
        let concepts = [
            concept(&["contrato", "contratos"], ConceptKind::Word),
            concept(&["xt 6578", "xt6578"], ConceptKind::Code),
            concept(&["foto", "fotos"], ConceptKind::Word),
        ];
        assert_eq!(
            shown(QueryWords::new(&concepts, &[false, true, true]).marks()),
            [
                ("contrato", false),
                ("contratos", false),
                ("xt 6578", true),
                ("xt6578", true),
                ("foto", true),
                ("fotos", false),
            ]
        );
        assert!(QueryWords::new(&[], &[]).marks().is_empty());
    }

    #[test]
    fn marks_are_bounded() {
        // SPEC-0002-R76: at most 64, each of at most 64 characters, each once.
        let long = "é".repeat(MAX_MARK_CHARS + 1);
        let longest = "é".repeat(MAX_MARK_CHARS);
        let mut concepts = vec![
            concept(&["joined", &long, &longest], ConceptKind::Word),
            concept(&["other", "joined"], ConceptKind::Word),
        ];
        concepts.extend((0..MAX_MARKS).map(|n| concept(&[&format!("w{n}")], ConceptKind::Word)));

        let words = QueryWords::new(&concepts, &[false, true]);
        let marks = words.marks();
        assert_eq!(words.concepts(), MAX_CONCEPTS);
        assert_eq!(marks.len(), MAX_MARKS);
        assert_eq!(
            &shown(marks)[..4],
            [
                ("joined", false),
                (longest.as_str(), false),
                ("other", true),
                ("w0", false),
            ]
        );
        assert!(marks.iter().all(|mark| mark.text != long));
        // The text itself is still found.
        assert_eq!(words.concepts_in(&long), 1);
    }

    #[test]
    fn a_long_query_finds_its_last_words() {
        // SPEC-0010-R78: 40 words with two forms have more forms than one list
        // of marks holds.
        let concepts: Vec<Concept> = (0..40)
            .map(|n| concept(&[&format!("w{n}"), &format!("w{n}s")], ConceptKind::Word))
            .collect();
        let words = QueryWords::new(&concepts, &[]);
        assert_eq!(words.marks().len(), MAX_MARKS);
        assert_eq!(words.concepts_in("w39s and w38"), 1 << 39 | 1 << 38);
    }

    #[test]
    fn a_place_counts_once_for_a_concept() {
        // Two forms of one word begin at the same place; a joined spelling is a
        // form of both of its pieces.
        let concepts = [
            concept(&["covid", "covid19", "covid 19"], ConceptKind::Word),
            concept(&["19", "covid19"], ConceptKind::Word),
        ];
        let words = QueryWords::new(&concepts, &[true, false]);
        let mut found = places(&words, "covid 19, covid19");
        found.sort();
        assert_eq!(
            found,
            [
                (0, "covid 19".to_string()),
                (0, "covid19".to_string()),
                (1, "19".to_string()),
                (1, "covid19".to_string()),
            ]
        );
    }

    #[test]
    fn places_are_whole_words_inside_the_text() {
        // A seeded sweep: any marks of a few words over any text of them.
        const SIGNS: &[char] = &[
            'a', 'b', 'a', 'b', ' ', ' ', '-', '1', 'á', 'ß', '\u{301}', '中', '国', '_', '.',
        ];
        let mut seed = 0x5eed_u64;
        let mut next = move |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from((seed >> 33) % below).unwrap_or(0)
        };
        for _ in 0..4_000 {
            let mut some = |length: u64| -> String {
                (0..next(length))
                    .map(|_| SIGNS[next(SIGNS.len() as u64)])
                    .collect()
            };
            let concepts: Vec<Concept> = (0..3)
                .map(|_| {
                    let forms = [some(5), some(5)];
                    concept(&[&forms[0], &forms[1]], ConceptKind::Code)
                })
                .collect();
            let by_start = [seed & 1 == 0, seed & 2 == 0, seed & 4 == 0];
            let words = QueryWords::new(&concepts, &by_start);
            let chars: Vec<char> = (0..next(30))
                .map(|_| SIGNS[next(SIGNS.len() as u64)])
                .collect();

            let (in_text, _) = super::words(&chars);
            let mut seen = HashSet::new();
            let mut last = 0;
            let mut covered = vec![false; chars.len()];
            words.each(&chars, &mut |concept, start, end| {
                assert!(concept < 3, "{chars:?}");
                assert!(start < end && end <= chars.len(), "{chars:?}");
                assert!(in_text.iter().any(|word| word.start == start), "{chars:?}");
                assert!(in_text.iter().any(|word| word.end == end), "{chars:?}");
                assert!(seen.insert((concept, start)), "{chars:?}");
                assert!(start >= last, "{chars:?}");
                last = start;
                covered[start..end].fill(true);
            });
            // The ranges are the places of all concepts together.
            let mut in_ranges = vec![false; chars.len()];
            for (start, end) in words.ranges(&chars) {
                in_ranges[start..end].fill(true);
            }
            assert!(
                covered
                    .iter()
                    .zip(&in_ranges)
                    .all(|(one, all)| !one || *all),
                "{chars:?}"
            );
        }
    }

    #[test]
    fn debug_output_has_no_text_of_the_query() {
        let shown = format!("{:?}", mark("contrato"));
        assert!(!shown.contains("contrato"), "{shown}");
        let words = QueryWords::new(&[concept(&["contrato"], ConceptKind::Word)], &[]);
        let shown = format!("{words:?}");
        assert!(!shown.contains("contrato"), "{shown}");
    }
}
