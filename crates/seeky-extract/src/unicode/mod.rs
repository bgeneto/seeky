//! Unicode NFC for the normalizer (SPEC-0008-R5).
//!
//! The implementation is canonical-composition based: singleton canonical
//! decompositions are folded first, combining marks are reordered by their
//! canonical combining class, and then base plus mark pairs are composed with
//! the canonical composition table (Hangul is composed algorithmically). That
//! is equivalent to full NFC for the canonical compositions the table models,
//! and it keeps `seeky-extract` free of a new dependency (SPEC-0008 §7 Q5:
//! every added crate needs a licence pin and a `candidates.md` entry, which is
//! the orchestrator's, not this work package's).

mod tables;

use tables::{COMBINING_CLASS, COMPOSITION, SINGLETON_DECOMPOSITION};

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

/// Canonical combining class of a character; `0` for starters.
#[must_use]
pub(crate) fn combining_class(character: char) -> u8 {
    let code = character as u32;
    COMBINING_CLASS
        .binary_search_by_key(&code, |&(candidate, _)| candidate)
        .map_or(0, |index| COMBINING_CLASS[index].1)
}

/// Single-code-point canonical decomposition, when the code point has one.
fn singleton(character: char) -> Option<char> {
    let code = character as u32;
    SINGLETON_DECOMPOSITION
        .binary_search_by_key(&code, |&(candidate, _)| candidate)
        .ok()
        .and_then(|index| char::from_u32(SINGLETON_DECOMPOSITION[index].1))
}

/// Canonical composition of `base` and `mark`, when one exists.
#[must_use]
pub(crate) fn compose(base: char, mark: char) -> Option<char> {
    let (left, right) = (base as u32, mark as u32);
    if (L_BASE..L_BASE + L_COUNT).contains(&left) && (V_BASE..V_BASE + V_COUNT).contains(&right) {
        let index = (left - L_BASE) * V_COUNT + (right - V_BASE);
        return char::from_u32(S_BASE + index * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&left)
        && (left - S_BASE).is_multiple_of(T_COUNT)
        && (T_BASE + 1..T_BASE + T_COUNT).contains(&right)
    {
        return char::from_u32(left + (right - T_BASE));
    }
    COMPOSITION
        .binary_search_by(|&(candidate_base, candidate_mark, _)| {
            (candidate_base, candidate_mark).cmp(&(left, right))
        })
        .ok()
        .and_then(|index| char::from_u32(COMPOSITION[index].2))
}

/// Normalize `text` to Unicode NFC.
///
/// Returns the normalized string, the normalized index of every input
/// character (two characters that compose share one index), and the number of
/// characters whose composed form differs from the input, so the normalizer can
/// report `join` counts (SPEC-0008-R5).
pub(crate) fn nfc(text: &str) -> (String, Vec<u32>, u32) {
    // Fold singleton decompositions first: NFC maps U+212B to U+00C5, for
    // example. Iterate to a fixed point for chained singletons, bounded so a
    // malformed table can never loop.
    let mut folded: Vec<(char, u32)> = Vec::with_capacity(text.chars().count());
    for (index, character) in text.chars().enumerate() {
        let mut current = character;
        let mut guard = 0;
        while let Some(target) = singleton(current) {
            current = target;
            guard += 1;
            if guard > 8 {
                break;
            }
        }
        folded.push((current, u32::try_from(index).unwrap_or(u32::MAX)));
    }

    // Canonical ordering: stable sort of each run of nonzero combining class.
    let mut ordered: Vec<(char, u32)> = Vec::with_capacity(folded.len());
    let mut run: Vec<(char, u32)> = Vec::new();
    for entry in folded {
        if combining_class(entry.0) == 0 {
            flush_run(&mut run, &mut ordered);
            ordered.push(entry);
        } else {
            run.push(entry);
        }
    }
    flush_run(&mut run, &mut ordered);

    // Canonical composition, with the UAX #15 blocking rule.
    let mut composed: Vec<char> = Vec::with_capacity(ordered.len());
    let mut forward: Vec<u32> = vec![0; text.chars().count()];
    let mut starter: Option<usize> = None;
    let mut last_class: u8 = 0;
    let mut changed: u32 = 0;
    for (character, input_index) in ordered {
        let class = combining_class(character);
        if let Some(position) = starter {
            let blocked = last_class != 0 && last_class >= class;
            if !blocked && let Some(merged) = compose(composed[position], character) {
                composed[position] = merged;
                changed += 1;
                if let Some(slot) = forward.get_mut(usize::try_from(input_index).unwrap_or(0)) {
                    *slot = u32::try_from(position).unwrap_or(u32::MAX);
                }
                continue;
            }
        }
        if class == 0 {
            starter = Some(composed.len());
        }
        last_class = class;
        if let Some(slot) = forward.get_mut(usize::try_from(input_index).unwrap_or(0)) {
            *slot = u32::try_from(composed.len()).unwrap_or(u32::MAX);
        }
        composed.push(character);
    }
    (composed.into_iter().collect(), forward, changed)
}

fn flush_run(run: &mut Vec<(char, u32)>, out: &mut Vec<(char, u32)>) {
    if run.is_empty() {
        return;
    }
    run.sort_by_key(|entry| combining_class(entry.0));
    out.append(run);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalized(text: &str) -> String {
        nfc(text).0
    }
    // SPEC-0008-R5: NFC recomposes decomposed Latin text.
    #[test]
    fn decomposed_portuguese_is_recomposed() {
        let decomposed = "cafe\u{0301} ac\u{0327}u\u{0301}car sa\u{0303}o";
        assert_eq!(normalized(decomposed), "café açúcar são");
    }

    // SPEC-0008-R5: an already-NFC string is unchanged and reports nothing.
    #[test]
    fn nfc_of_normalized_text_is_unchanged() {
        let (text, _, changed) = nfc("café São Paulo");
        assert_eq!(text, "café São Paulo");
        assert_eq!(changed, 0);
    }

    // SPEC-0008-R5: canonical ordering runs before composition.
    #[test]
    fn marks_are_reordered_into_canonical_order() {
        // Ogonek (class 202) sorts before acute (class 230), so both input
        // orders compose identically: the precomposed ogonek plus a free acute.
        let expected = "\u{0105}\u{0301}";
        assert_eq!(normalized("a\u{0301}\u{0328}"), expected);
        assert_eq!(normalized("a\u{0328}\u{0301}"), expected);
    }

    // SPEC-0008-R5: singleton canonical decompositions are folded.
    #[test]
    fn singleton_decompositions_are_folded() {
        assert_eq!(normalized("\u{212B}"), "\u{00C5}");
    }

    // SPEC-0008-R5: Hangul is composed algorithmically.
    #[test]
    fn hangul_jamo_is_composed() {
        assert_eq!(normalized("\u{1100}\u{1161}"), "\u{AC00}");
        assert_eq!(normalized("\u{1100}\u{1161}\u{11A8}"), "\u{AC01}");
    }

    // SPEC-0008-R5: Vietnamese with stacked marks composes through the chain.
    #[test]
    fn stacked_marks_compose_through_the_chain() {
        assert_eq!(normalized("e\u{0302}\u{0301}"), "\u{1EBF}");
    }

    // SPEC-0008-R5: characters with no composition survive unchanged.
    #[test]
    fn uncomposable_characters_are_preserved() {
        assert_eq!(normalized("日本語テキスト"), "日本語テキスト");
        assert_eq!(normalized("עברית"), "עברית");
    }

    // SPEC-0008-R5: the function is idempotent, which the normalizer relies on.
    #[test]
    fn nfc_is_idempotent() {
        for sample in ["cafe\u{0301}", "a\u{0301}\u{0328}", "\u{1100}\u{1161}"] {
            let once = normalized(sample);
            assert_eq!(normalized(&once), once);
        }
    }
}
