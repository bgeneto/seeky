//! The words to mark in a text, and the one matcher that finds them
//! (ADR-0109 decision 10, SPEC-0002-R76).
//!
//! The snippet of a PDF or HTML preview uses this matcher. Markdown and Office
//! use a second one in TypeScript. Both pass `tests/fixtures/marks.json`.

use crate::is_combining_mark;
use crate::normalize::push_folded_char;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

/// A list of marks, ready to be searched in any number of texts.
///
/// A word is a run of letters and digits with its combining marks, compared
/// folded. In a script without spaces each character stands for itself, so a
/// mark is found inside a run (SPEC-0011-R12).
pub struct Marker {
    /// Marks by their first word, which the text has to say whole.
    by_first_word: HashMap<Vec<char>, Vec<Pattern>>,
    /// Marks of one word that is only the start of a word.
    starts: Vec<Vec<char>>,
}

/// The words of one mark after the first one.
struct Pattern {
    rest: Vec<PatternWord>,
    start: bool,
}

struct PatternWord {
    folded: Vec<char>,
    /// Nothing stands between this word and the one before it.
    joined: bool,
}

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
        push_folded_char(character, &mut |mapped| {
            if !is_combining_mark(mapped) {
                folded.push(mapped);
            }
        });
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
    /// Read the first [`MAX_MARKS`] marks. A mark without a word, or longer
    /// than [`MAX_MARK_CHARS`], is left out.
    #[must_use]
    pub fn new(marks: &[Mark]) -> Self {
        let mut marker = Self {
            by_first_word: HashMap::new(),
            starts: Vec::new(),
        };
        for mark in marks.iter().take(MAX_MARKS) {
            let chars: Vec<char> = mark.text.chars().take(MAX_MARK_CHARS + 1).collect();
            if chars.len() > MAX_MARK_CHARS {
                continue;
            }
            let (found, folded) = words(&chars);
            let text = |word: &Word| folded[word.from..word.to].to_vec();
            let Some((first, others)) = found.split_first() else {
                continue;
            };
            if others.is_empty() && mark.start {
                marker.starts.push(text(first));
                continue;
            }
            let mut before = first.end;
            let rest = others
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
            marker
                .by_first_word
                .entry(text(first))
                .or_default()
                .push(Pattern {
                    rest,
                    start: mark.start,
                });
        }
        marker
    }

    /// The half-open character ranges of all marks in `chars`: sorted, joined
    /// where they overlap or touch, at most `max` of them.
    #[must_use]
    pub fn ranges(&self, chars: &[char], max: usize) -> Vec<(usize, usize)> {
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        if max == 0 || (self.by_first_word.is_empty() && self.starts.is_empty()) {
            return ranges;
        }
        let (words, folded) = words(chars);
        let text = |word: &Word| &folded[word.from..word.to];
        for (at, first) in words.iter().enumerate() {
            let mut end = None;
            if self.starts.iter().any(|s| text(first).starts_with(s)) {
                end = Some(first.end);
            }
            for pattern in self.by_first_word.get(text(first)).into_iter().flatten() {
                let Some(found) = words.get(at..=at + pattern.rest.len()) else {
                    continue;
                };
                let matches = pattern.rest.iter().enumerate().all(|(n, wanted)| {
                    let (before, word) = (&found[n], &found[n + 1]);
                    let is_start = pattern.start && n + 1 == pattern.rest.len() && !word.alone;
                    (!wanted.joined || before.end == word.start)
                        && if is_start {
                            text(word).starts_with(&wanted.folded)
                        } else {
                            text(word) == wanted.folded
                        }
                });
                if matches {
                    end = end.max(found.last().map(|word| word.end));
                }
            }
            let Some(end) = end else {
                continue;
            };
            if let Some(last) = ranges.last_mut()
                && first.start <= last.1
            {
                last.1 = last.1.max(end);
            } else if ranges.len() < max {
                ranges.push((first.start, end));
            } else {
                break;
            }
        }
        ranges
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // SPEC-0002-R76: at most 64 marks of at most 64 characters.
        let mut marks: Vec<Mark> = (0..MAX_MARKS).map(|n| mark(&format!("w{n}"))).collect();
        marks.push(mark("beyond"));
        assert_eq!(
            marked(&Marker::new(&marks), "w63 beyond"),
            vec!["w63".to_string()]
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

    #[test]
    fn debug_output_has_no_text_of_the_query() {
        let shown = format!("{:?}", mark("contrato"));
        assert!(!shown.contains("contrato"), "{shown}");
    }
}
