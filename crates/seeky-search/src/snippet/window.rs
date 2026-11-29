//! Window selection and clipping (SPEC-0011 §4.3, R6).
//!
//! Every index in this module is a **character** index relative to the passage,
//! never a byte offset: the passage is converted to bytes once, at the end, by
//! [`super::offsets::CharMap`] (R33). The window is built from whole sentences,
//! so its ends are sentence boundaries; only a sentence longer than
//! `window_max_chars` is clipped, and then at a word boundary (or, for a script
//! without spaces, at the last character that fits).

use super::segment::Sentence;

/// One selected window: character indices relative to the passage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Window {
    /// Inclusive character start.
    pub(super) start: u32,
    /// Exclusive character end.
    pub(super) end: u32,
}

impl Window {
    /// Length in characters (tests only: the engine asks the map for bytes).
    #[cfg(test)]
    pub(super) fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }
}

/// Select the window of the best-scoring sentence (SPEC-0011 §4.3).
///
/// `scores` is aligned 1:1 with `sentences` and finite. `first_match` is the
/// earliest query-term match inside the passage, used only to place the window
/// of an over-long sentence (R6 step 4). The result is never wider than
/// `max_chars` and never crosses the passage (the sentences do not).
pub(super) fn select(
    chars: &[char],
    sentences: &[Sentence],
    scores: &[f32],
    max_chars: usize,
    min_chars: usize,
    first_match: Option<u32>,
) -> Window {
    debug_assert!(!sentences.is_empty());
    debug_assert_eq!(sentences.len(), scores.len());

    // Total tie-break of SPEC-0010 R8: score desc, sentence start asc. A strict
    // comparison keeps the earliest sentence on a tie, which is also the
    // semantic-only preference of R10/R-b.
    let mut best = 0_usize;
    for (index, score) in scores.iter().enumerate() {
        if score.total_cmp(&scores[best]).is_gt() {
            best = index;
        }
    }
    let mut first = best;
    let mut last = best;
    let mut start = sentences[best].start;
    let mut end = sentences[best].end;

    // Forward while the window stays inside the maximum.
    while last + 1 < sentences.len() {
        let candidate = sentences[last + 1].end;
        if (candidate - start) as usize > max_chars {
            break;
        }
        last += 1;
        end = candidate;
    }
    // Backward until the minimum is met, never past the maximum.
    while first > 0 && ((end - start) as usize) < min_chars {
        let candidate = sentences[first - 1].start;
        if (end - candidate) as usize > max_chars {
            break;
        }
        first -= 1;
        start = candidate;
    }

    // A single sentence longer than the maximum: clip forward from the first
    // match (or the sentence start) to the nearest word boundary.
    if (end - start) as usize > max_chars {
        if let Some(found) = first_match.filter(|found| *found >= start && *found < end) {
            start = found;
        }
        let floor = start as usize;
        let limit = floor.saturating_add(max_chars).min(end as usize);
        let clipped = word_floor(chars, floor, limit);
        end = u32::try_from(clipped).unwrap_or(end);
    }
    Window { start, end }
}

/// The greatest word boundary in `(floor, limit]`.
///
/// A boundary is the position just after a whitespace run (the end of the last
/// complete word) or, when the span has no whitespace at all (CJK, Thai),
/// `limit` itself: a character boundary that never splits a word any further.
fn word_floor(chars: &[char], floor: usize, limit: usize) -> usize {
    let limit = limit.min(chars.len());
    if limit <= floor {
        return limit;
    }
    let mut position = limit;
    while position > floor && !chars[position - 1].is_whitespace() {
        position -= 1;
    }
    if position == floor {
        return limit;
    }
    while position > floor && chars[position - 1].is_whitespace() {
        position -= 1;
    }
    position.max(floor + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snippet::segment::sentences;

    fn window_of(text: &str, max: usize, min: usize, scores: &[f32]) -> Window {
        let chars: Vec<char> = text.chars().collect();
        let sentences = sentences(text);
        assert_eq!(sentences.len(), scores.len(), "fixture scores");
        select(&chars, &sentences, scores, max, min, None)
    }

    fn slice(text: &str, window: Window) -> String {
        text.chars()
            .skip(window.start as usize)
            .take(window.len() as usize)
            .collect()
    }

    #[test]
    fn window_respects_min_and_max_bounds() {
        // SPEC-0011-R6: a window is at most max characters and at least min when
        // the passage allows it.
        let text = format!(
            "{}. {}. {}. {}. {}.",
            "A".repeat(80),
            "B".repeat(80),
            "C".repeat(80),
            "D".repeat(80),
            "E".repeat(80)
        );
        let chars: Vec<char> = text.chars().collect();
        let sentences = sentences(&text);
        // The best sentence is the second one; expansion reaches the minimum
        // backwards and never the maximum forwards.
        let scores = [0.1, 0.9, 0.2, 0.1, 0.0];
        let window = select(&chars, &sentences, &scores, 200, 150, None);
        assert!(window.len() as usize <= 200, "{}", window.len());
        assert!(window.len() as usize >= 150, "{}", window.len());
        let window = select(&chars, &sentences, &scores, 320, 200, None);
        assert!(window.len() as usize <= 320);
        assert!(window.len() as usize >= 200);
    }

    #[test]
    fn window_clips_at_sentence_then_word_boundary() {
        // SPEC-0011-R6: a sentence longer than the maximum is clipped at a word
        // boundary, never inside a word.
        let text = format!("{} tail words here.", "word ".repeat(80));
        let window = window_of(&text, 60, 20, &[1.0]);
        let slice = slice(&text, window);
        assert!(slice.chars().count() <= 60);
        assert!(!slice.ends_with(' '), "trailing space: {slice:?}");
        assert!(
            text.chars()
                .nth(window.end as usize)
                .is_none_or(|next| next.is_whitespace() || next == '.' || next == 'w'),
            "clipped inside a word: {:?}",
            slice.chars().rev().take(20).collect::<String>()
        );
        // Every word in the slice is whole.
        for word in slice.split_whitespace() {
            assert!(text.contains(word));
        }
    }

    #[test]
    fn window_never_crosses_passage_span() {
        // SPEC-0011-R6, R8: sentences are inside the passage, so the window is.
        let text = "Primeira frase. Segunda frase. Terceira frase.";
        let scores = [1.0, 1.0, 1.0];
        let window = window_of(text, 30, 10, &scores);
        assert!(window.end as usize <= text.chars().count());
        assert!(window.start <= window.end);
        // The tied best sentence is the first one.
        assert_eq!(window.start, 0);
    }

    #[test]
    fn window_bounds_are_characters_not_bytes() {
        // SPEC-0011-R6: a CJK window keeps 200 characters, not 200 bytes.
        let text = "索".repeat(1_000);
        let chars: Vec<char> = text.chars().collect();
        let sentence = Sentence {
            start: 0,
            end: 1_000,
        };
        let window = select(&chars, &[sentence], &[1.0], 200, 200, None);
        assert_eq!(window.len(), 200);
        let bytes: usize = text
            .chars()
            .skip(window.start as usize)
            .take(window.len() as usize)
            .map(char::len_utf8)
            .sum();
        assert_eq!(bytes, 600);
    }

    #[test]
    fn clipped_window_starts_at_the_first_match() {
        // SPEC-0011-R6 step 4: an over-long sentence starts at the first match.
        let text = format!("{} needle {}", "pad ".repeat(40), "tail ".repeat(40));
        let chars: Vec<char> = text.chars().collect();
        let sentences = sentences(&text);
        let needle = text.find("needle").expect("needle");
        let needle_char = text[..needle].chars().count() as u32;
        let window = select(&chars, &sentences, &[1.0], 100, 20, Some(needle_char));
        assert_eq!(window.start, needle_char);
        assert!(window.len() as usize <= 100);
    }
}
