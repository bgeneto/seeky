//! Where the passage of a search result begins in the text of a preview
//! (SPEC-0002-R81, SPEC-0014-R138).
//!
//! The screen does the same in TypeScript. Both pass
//! `tests/fixtures/preview-passage/examples.json`.

use crate::is_combining_mark;
use crate::normalize::push_folded_char;

/// The characters of a passage that count.
const MAX_PASSAGE_CHARS: usize = 200;

/// The byte offset in `text` where the first 200 characters of `passage` first
/// stand, compared without regard to case and accents, with every run of white
/// space as one space and the ends of the passage cut. A passage without a
/// character has no place.
#[must_use]
pub fn find_passage(text: &str, passage: &str) -> Option<usize> {
    let end = passage
        .char_indices()
        .nth(MAX_PASSAGE_CHARS)
        .map_or(passage.len(), |(at, _)| at);
    let (wanted, _) = folded(&passage[..end]);
    if wanted.is_empty() {
        return None;
    }
    let (searched, origin) = folded(text);
    searched.find(&wanted).map(|at| origin[at])
}

/// `text` as it is compared, and for each byte of the result the byte offset in
/// `text` of the character that it comes from.
fn folded(text: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(text.len());
    let mut origin = Vec::with_capacity(text.len());
    let mut space = None;
    for (at, character) in text.char_indices() {
        if is_combining_mark(character) {
            continue;
        }
        if character.is_whitespace() {
            if !out.is_empty() {
                space.get_or_insert(at);
            }
            continue;
        }
        if let Some(space) = space.take() {
            out.push(' ');
            origin.push(space);
        }
        push_folded_char(character, &mut |mapped| {
            if !is_combining_mark(mapped) {
                out.push(mapped);
                origin.resize(out.len(), at);
            }
        });
    }
    (out, origin)
}
