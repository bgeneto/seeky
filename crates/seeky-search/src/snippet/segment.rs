//! Sentence segmentation over the passage (SPEC-0011 §5.1, R7).
//!
//! Boundaries follow the Unicode sentence rules closely enough for the launch
//! languages and are expressed as **character indices relative to the passage**:
//! the caller adds the passage's start character and converts to bytes once
//! (R33). The rules are deterministic and need no OS locale data, no dictionary,
//! and no wall clock, so the same text yields the same boundaries on every
//! platform (R7, R13).
//!
//! Deliberate simplifications, each with a test:
//!
//! * a terminator ends a sentence only when it is followed by whitespace (or the
//!   end of the passage) and the next non-space character is not lowercase, so
//!   `example.com` and `i.e. foo` stay whole;
//! * the committed abbreviation table of §5.1 never ends a sentence, and a
//!   single capital letter (`J. Silva`) is an initial, not a terminator;
//! * CJK terminators (`。！？`) end a sentence without a following space;
//! * Thai has no terminator, so a Thai paragraph is one long sentence;
//! * a paragraph break (`\n`, `\r\n`) always ends a sentence.

/// Portuguese and English abbreviations that never end a sentence (§5.1).
///
/// Extend only with a test: the table is the committed fixture of R7.
pub(super) const ABBREVIATIONS: [&str; 23] = [
    // Portuguese.
    "sr.", "sra.", "dr.", "dra.", "prof.", "art.", "ex.", "pág.", "etc.", "vs.", "cf.", "n.º",
    // English (shared spellings are not repeated).
    "mr.", "mrs.", "ms.", "no.", "fig.", "eq.", "e.g.", "i.e.", "approx.", "dept.", "inc.",
];

/// One sentence as a half-open character range inside the passage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Sentence {
    /// Inclusive character offset inside the passage.
    pub(super) start: u32,
    /// Exclusive character offset inside the passage.
    pub(super) end: u32,
}

impl Sentence {
    /// Length in characters (tests only: the engine uses character indices).
    #[cfg(test)]
    pub(super) fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }
}

/// Segment one passage into sentences, in text order.
///
/// Never returns a sentence with no characters; an all-whitespace passage has no
/// sentences.
pub(super) fn sentences(text: &str) -> Vec<Sentence> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Sentence> = Vec::new();
    let mut start = 0_usize;
    let mut index = 0_usize;
    while index < chars.len() {
        let character = chars[index];
        if is_paragraph_break(character) {
            push_sentence(&chars, start, index, &mut out);
            index += 1;
            while index < chars.len() && chars[index].is_whitespace() {
                index += 1;
            }
            start = index;
            continue;
        }
        if !is_terminator(character) {
            index += 1;
            continue;
        }
        // A run of terminators (`...`, `?!`) closes one sentence.
        let mut terminator_end = index + 1;
        while terminator_end < chars.len() && is_terminator(chars[terminator_end]) {
            terminator_end += 1;
        }
        // Closing quotes and brackets stay with the sentence (§5.1).
        let mut after = terminator_end;
        while after < chars.len() && is_closer(chars[after]) {
            after += 1;
        }
        if ends_sentence(&chars, index, character, after) {
            push_sentence(&chars, start, after, &mut out);
            index = after;
            while index < chars.len() && chars[index].is_whitespace() {
                index += 1;
            }
            start = index;
            continue;
        }
        index = after;
    }
    push_sentence(&chars, start, chars.len(), &mut out);
    out
}

fn push_sentence(chars: &[char], from: usize, to: usize, out: &mut Vec<Sentence>) {
    let mut start = from;
    let mut end = to.min(chars.len());
    while start < end && chars[start].is_whitespace() {
        start += 1;
    }
    while end > start && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    if start < end {
        out.push(Sentence {
            start: start as u32,
            end: end as u32,
        });
    }
}

/// Whether the terminator at `index` closes a sentence.
fn ends_sentence(chars: &[char], index: usize, terminator: char, after: usize) -> bool {
    let next = chars.get(after).copied();
    // Scripts without spaces break on their own terminators directly.
    if is_unspaced_terminator(terminator) {
        return true;
    }
    match next {
        None => true,
        Some(next) if next.is_whitespace() => {
            if is_abbreviation(chars, index) || is_initial(chars, index) {
                return false;
            }
            let following = chars[after..]
                .iter()
                .find(|character| !character.is_whitespace());
            // A lowercase continuation is not a sentence start (§5.1).
            !following.is_some_and(|character| character.is_lowercase())
        }
        // No space after the terminator: `example.com`, `3.14`, `v1.2` stay whole.
        Some(_) => false,
    }
}

/// Whether the token ending at `index` is in the §5.1 abbreviation table.
fn is_abbreviation(chars: &[char], index: usize) -> bool {
    if chars[index] != '.' {
        return false;
    }
    // `n.º` ends with `º`, not `.`, but the table is matched on the suffix that
    // precedes the terminator, so a twelve-character window is enough for every
    // committed entry.
    let from = index.saturating_sub(12);
    let suffix: String = chars[from..=index]
        .iter()
        .flat_map(|character| character.to_lowercase())
        .collect();
    ABBREVIATIONS
        .iter()
        .any(|abbreviation| suffix.ends_with(abbreviation))
}

/// Whether `X.` is a single-capital initial (`J. Silva`).
fn is_initial(chars: &[char], index: usize) -> bool {
    if index == 0 {
        return false;
    }
    let letter = chars[index - 1];
    if !letter.is_uppercase() {
        return false;
    }
    index == 1 || !chars[index - 2].is_alphanumeric()
}

fn is_terminator(character: char) -> bool {
    matches!(character, '.' | '!' | '?' | '。' | '！' | '？' | '…')
}

fn is_unspaced_terminator(character: char) -> bool {
    matches!(character, '。' | '！' | '？')
}

fn is_paragraph_break(character: char) -> bool {
    matches!(character, '\n' | '\r')
}

fn is_closer(character: char) -> bool {
    matches!(
        character,
        '"' | '\'' | '»' | '”' | '’' | ')' | ']' | '}' | '」' | '』'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(text: &str) -> Vec<String> {
        sentences(text)
            .into_iter()
            .map(|sentence| {
                text.chars()
                    .skip(sentence.start as usize)
                    .take(sentence.len() as usize)
                    .collect()
            })
            .collect()
    }

    #[test]
    fn segmentation_abbreviation_table_pt_and_en() {
        // SPEC-0011-R7: the §5.1 table never ends a sentence, in both languages.
        let pt = "O Sr. Silva chegou às 9 h. A reunião começou. O Dr. Costa falou.";
        assert_eq!(
            texts(pt),
            vec![
                "O Sr. Silva chegou às 9 h.",
                "A reunião começou.",
                "O Dr. Costa falou."
            ]
        );
        let en = "Mr. Smith met Dr. Jones at 5 p.m. The results, i.e. the means, match. \
                  Fig. 2 shows it, e.g. the trend.";
        assert_eq!(
            texts(en),
            vec![
                "Mr. Smith met Dr. Jones at 5 p.m.",
                "The results, i.e. the means, match.",
                "Fig. 2 shows it, e.g. the trend."
            ]
        );
        // A single capital letter is an initial, not a terminator.
        assert_eq!(texts("J. Silva wrote it."), vec!["J. Silva wrote it."]);
        // A decimal and a dotted name stay whole.
        assert_eq!(texts("Pi is 3.14 exactly."), vec!["Pi is 3.14 exactly."]);
        assert_eq!(
            texts("Visit example.com today. Then leave."),
            vec!["Visit example.com today.", "Then leave."]
        );
    }

    #[test]
    fn segmentation_handles_cjk_and_thai() {
        // SPEC-0011-R7: no spaces are required, and Thai stays one sentence.
        assert_eq!(
            texts("索引を作成します。検索は高速です！本当ですか？"),
            vec!["索引を作成します。", "検索は高速です！", "本当ですか？"]
        );
        assert_eq!(
            texts("การค้นหาข้อความ ทำงานได้เร็ว"),
            vec!["การค้นหาข้อความ ทำงานได้เร็ว"]
        );
        assert_eq!(texts("第一行。\n第二行。"), vec!["第一行。", "第二行。"]);
    }

    #[test]
    fn segmentation_keeps_quotes_with_their_sentence() {
        // SPEC-0011-R7, §5.1: a terminator inside a quoted span keeps the quote.
        assert_eq!(
            texts("Ele disse \"acabou.\" Depois saiu."),
            vec!["Ele disse \"acabou.\"", "Depois saiu."]
        );
    }

    #[test]
    fn segmentation_is_platform_independent() {
        // SPEC-0011-R7: a committed golden fixture with identical boundaries on
        // every platform that runs the suite.
        let text = include_str!("../../tests/fixtures/snippet/segmentation.txt");
        let golden = include_str!("../../tests/fixtures/snippet/segmentation.golden");
        let expected: Vec<(u32, u32)> = golden
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let (start, end) = line.split_once(' ').expect("start end");
                (start.parse().expect("start"), end.parse().expect("end"))
            })
            .collect();
        let actual: Vec<(u32, u32)> = sentences(text)
            .into_iter()
            .map(|sentence| (sentence.start, sentence.end))
            .collect();
        assert_eq!(actual, expected, "GENERATED {actual:?}");
        // Deterministic across calls.
        assert_eq!(sentences(text), sentences(text));
    }
}
