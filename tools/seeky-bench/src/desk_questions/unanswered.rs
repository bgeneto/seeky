//! What questions without an answer need (SPEC-0004-R32): whether some file
//! has a set of words, and a question of the maker with another value. Words
//! are compared as the maker compares them, by its own search.

use super::census::Census;
use super::kinds::Draft;
use super::select::{self, Candidate};
use super::words::{self, mix};
use super::{DeskQuestion, DeskSource, check};
use crate::Result;

/// New values that are tried for one question: a file may have the first.
const TRIES: u64 = 8;

/// For each set of words, whether one name or one passage of some file has all
/// of them. A set without a word is in no file.
///
/// # Errors
///
/// When the source cannot be read, or gives two files the same number.
pub fn in_one_place(source: &dyn DeskSource, sought: &[Vec<&str>]) -> Result<Vec<bool>> {
    let census = Census::take(source)?;
    let (at, mut candidates): (Vec<usize>, Vec<Candidate>) = sought
        .iter()
        .enumerate()
        .filter_map(|(at, typed)| Some((at, Candidate::sought(Draft::sought(typed)?))))
        .unzip();
    check::check(source, &census, &mut candidates, 0)?;
    let mut found = vec![false; sought.len()];
    for (at, candidate) in at.into_iter().zip(candidates) {
        // The check drops the wording of which some file has all words.
        found[at] = candidate
            .draft
            .variants
            .iter()
            .any(|variant| !variant.alive);
    }
    Ok(found)
}

/// The words of three letters or more that a file must have to be about a
/// question. A filter and a word to leave out are not among them.
#[must_use]
pub fn long_words(text: &str) -> Vec<&str> {
    text.split_whitespace()
        .filter(|typed| {
            !["ext:", "in:", "-"]
                .iter()
                .any(|start| typed.starts_with(start))
        })
        .flat_map(words::words)
        .filter(|word| words::letters(word) >= 3)
        .collect()
}

/// A text without regard to case, accents, and what stands between the words.
#[must_use]
pub fn text_key(text: &str) -> u64 {
    words::sequence_key(words::words(text))
}

/// A question with one value replaced by another of the same shape.
pub struct ValueChange {
    /// The question it was made from, by its place.
    pub question: usize,
    pub text: String,
    /// The new value: no file may have it.
    pub word: String,
    pub language: &'static str,
}

/// The changes that each question allows, the questions and their changes in
/// the order of the seed. A question allows one when it has a value and a word
/// without digits, of three letters or more, that the search can still find.
#[must_use]
pub fn value_changes(questions: &[&DeskQuestion], seed: &str) -> Vec<ValueChange> {
    let mut order: Vec<(u64, usize)> = questions
        .iter()
        .enumerate()
        .map(|(at, question)| {
            let order = select::rank(seed, "value_changed", text_key(&question.text));
            (order, at)
        })
        .collect();
    order.sort_unstable();
    let mut changes = Vec::new();
    for (order, at) in order {
        let text = &questions[at].text;
        let anchored =
            words::words(text).any(|word| words::digits(word) == 0 && words::letters(word) >= 3);
        let values: Vec<&str> = words::words(text).filter(|word| is_value(word)).collect();
        if !anchored || values.is_empty() {
            continue;
        }
        let old = values[(order % values.len() as u64) as usize];
        // `old` is a part of `text`.
        let from = old.as_ptr() as usize - text.as_ptr() as usize;
        for attempt in 0..TRIES {
            let word = another(old, mix(order ^ attempt));
            if word == old || !is_value(&word) {
                continue;
            }
            let mut changed = text.clone();
            changed.replace_range(from..from + old.len(), &word);
            changes.push(ValueChange {
                question: at,
                text: changed,
                word,
                language: questions[at].language,
            });
        }
    }
    changes
}

/// Whether the digits of a word are a value: three or more side by side, and
/// not a year or a date. Shorter runs are months, days, and hours.
fn is_value(word: &str) -> bool {
    let runs: Vec<&str> = word
        .split(|c: char| !c.is_ascii_digit())
        .filter(|run| !run.is_empty())
        .collect();
    runs.iter().any(|run| run.len() >= 3) && !matches!(runs[..], [run] if is_date(run))
}

/// A year, or a date written as `YYYYMMDD`.
fn is_date(digits: &str) -> bool {
    let number = |from: usize, to: usize| digits.get(from..to).and_then(|d| d.parse::<u32>().ok());
    let is_year = number(0, 4).is_some_and(|year| (1900..=2099).contains(&year));
    let month_and_day = || {
        number(4, 6).is_some_and(|month| (1..=12).contains(&month))
            && number(6, 8).is_some_and(|day| (1..=31).contains(&day))
    };
    is_year && (digits.len() == 4 || (digits.len() == 8 && month_and_day()))
}

/// Each digit by a digit, each other character as it is. A zero at the start of
/// a run stays one, and no other digit becomes one there.
fn another(word: &str, seed: u64) -> String {
    let mut in_run = false;
    word.chars()
        .enumerate()
        .map(|(at, character)| {
            let starts = !in_run;
            in_run = character.is_ascii_digit();
            if !in_run || (starts && character == '0') {
                return character;
            }
            let random = mix(seed ^ at as u64);
            let digit = if starts { 1 + random % 9 } else { random % 10 };
            char::from(b'0' + digit as u8)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_year_a_date_and_a_time_are_not_values() {
        for word in ["2019", "03", "20190304", "04T12", "12", "abc", "2019a"] {
            assert!(!is_value(word), "{word}");
        }
        for word in ["004512", "1234", "7310", "20191399", "ab123", "2019x045"] {
            assert!(is_value(word), "{word}");
        }
    }

    #[test]
    fn only_a_question_that_keeps_a_word_without_digits_is_changed() {
        let question = |text: &str| DeskQuestion {
            kind: seeky_eval::QueryKind::CodeNumber,
            text: text.to_string(),
            language: "pt",
            answer: seeky_eval::AnswerUnit::Family,
            targets: vec![0],
            evidence: None,
        };
        let (alone, beside) = (question("nf-004512"), question("Telhado nf-004512 2019"));
        let changes = value_changes(&[&alone, &beside], "seed");
        assert!(!changes.is_empty());
        for change in changes {
            assert_eq!(change.question, 1);
            assert_eq!(change.text, format!("Telhado nf-{} 2019", change.word));
            assert_ne!(change.word, "004512");
        }
    }

    #[test]
    fn another_value_has_the_shape_of_the_old_one() {
        for seed in 0..200 {
            let new = another("ab-0045x120", seed);
            let shape = |word: &str| -> String {
                word.chars()
                    .map(|c| if c.is_ascii_digit() { '9' } else { c })
                    .collect()
            };
            assert_eq!(shape(&new), "ab-9999x999");
            assert_eq!(&new[3..4], "0", "{new}");
            assert_ne!(&new[8..9], "0", "{new}");
        }
    }
}
