//! Many folded names in one text, and the places of the pieces of their words by
//! their first two bytes. A search reads the lists of the forms of its words in
//! place of every name (SPEC-0006-R57).

use super::{PIECE_MARK, character_at};

/// Follows each name of an arena. It is no letter and no digit, so no word runs
/// into the next name.
const END: char = '\0';

/// One list for each pair of bytes.
const PAIRS: usize = 1 << 16;

/// Names one behind the other in one text, numbered in the order in which they
/// were added.
pub(super) struct Arena {
    text: String,
    /// Where each name starts, and after them where the next one would.
    starts: Vec<u32>,
}

impl Arena {
    pub(super) fn new() -> Self {
        Self {
            text: String::new(),
            starts: vec![0],
        }
    }

    /// Add the name that `write` appends. `None`, and no name, when a `u32`
    /// cannot say where it would end.
    pub(super) fn push(&mut self, write: impl FnOnce(&mut String)) -> Option<()> {
        let before = self.text.len();
        write(&mut self.text);
        self.text.push(END);
        match u32::try_from(self.text.len()) {
            Ok(next) => {
                self.starts.push(next);
                Some(())
            }
            Err(_) => {
                self.text.truncate(before);
                None
            }
        }
    }

    pub(super) fn len(&self) -> usize {
        self.starts.len() - 1
    }

    #[inline]
    pub(super) fn name(&self, at: usize) -> &str {
        &self.text[self.starts[at] as usize..self.starts[at + 1] as usize - 1]
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        (0..self.len()).map(|at| self.name(at))
    }

    /// The text from `place` on: the rest of a name, and the names behind it.
    #[inline]
    pub(super) fn from(&self, place: u32) -> &str {
        &self.text[place as usize..]
    }

    /// The name that holds `place`, and the byte of the place in it. The name is
    /// `from` or one behind it: the places of a list ascend, so the search goes
    /// on from the last one, in steps that double.
    #[inline]
    pub(super) fn owner(&self, from: usize, place: u32) -> (usize, usize) {
        let mut low = from;
        let mut step = 1;
        while self
            .starts
            .get(low + step)
            .is_some_and(|&start| start <= place)
        {
            low += step;
            step *= 2;
        }
        let high = self.starts.len().min(low + step);
        let at = low + self.starts[low..high].partition_point(|&start| start <= place) - 1;
        (at, (place - self.starts[at]) as usize)
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.text.len() + self.starts.len() * std::mem::size_of::<u32>()
    }
}

/// The places of the pieces of the words of an arena, in one list for each pair
/// of first bytes. The second byte of a pair is the next byte of the word that
/// is not the mark of its pieces, or 0 when the word ends there.
pub(super) struct Places {
    /// The list of the pair `p` is `places[from[p]..from[p + 1]]`.
    from: Vec<u32>,
    places: Vec<u32>,
}

impl Places {
    /// Sorted by counting: each list is counted, then filled in the order of the
    /// text, so the places of a list ascend.
    pub(super) fn new(arena: &Arena) -> Self {
        let mut from = vec![0_u32; PAIRS + 1];
        each_piece(&arena.text, |pair, _| from[pair + 1] += 1);
        for pair in 1..from.len() {
            from[pair] += from[pair - 1];
        }
        // Where the next place of each list goes.
        let mut next = from.clone();
        let mut places = vec![0_u32; from[PAIRS] as usize];
        each_piece(&arena.text, |pair, place| {
            places[next[pair] as usize] = place;
            next[pair] += 1;
        });
        Self { from, places }
    }

    /// Where the pieces start that begin with the byte `first` and whose word
    /// goes on with `second`.
    #[inline]
    pub(super) fn of(&self, first: u8, second: u8) -> &[u32] {
        let pair = pair(first, second);
        &self.places[self.from[pair] as usize..self.from[pair + 1] as usize]
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        (self.from.len() + self.places.len()) * std::mem::size_of::<u32>()
    }
}

#[inline]
fn pair(first: u8, second: u8) -> usize {
    usize::from(first) << 8 | usize::from(second)
}

/// Call `at` with the list and the place of each piece of a word of `text`. A
/// piece of one byte that another piece of its word follows stands in two lists:
/// its word goes on, and the piece ends.
fn each_piece(text: &str, mut at: impl FnMut(usize, u32)) {
    let bytes = text.as_bytes();
    let mut next = 0;
    let mut at_start = true;
    while next < bytes.len() {
        let place = next;
        let (letter, length) = character_at(text, place);
        next += length;
        if !letter {
            at_start = true;
            continue;
        }
        if !std::mem::take(&mut at_start) {
            continue;
        }
        let first = bytes[place];
        // An arena is shorter than a `u32` can say.
        let number = place as u32;
        if length > 1 {
            at(pair(first, bytes[place + 1]), number);
        } else {
            let marked = bytes.get(next) == Some(&(PIECE_MARK as u8));
            let after = next + usize::from(marked);
            let goes_on = character_at(text, after).0;
            let second = if goes_on { bytes[after] } else { 0 };
            at(pair(first, second), number);
            if marked && goes_on {
                at(pair(first, 0), number);
            }
        }
        // The other ASCII characters of a piece start nothing.
        while bytes.get(next).is_some_and(u8::is_ascii_alphanumeric) {
            next += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arena(names: &[&str]) -> Arena {
        let mut arena = Arena::new();
        for name in names {
            arena.push(|text| text.push_str(name)).unwrap();
        }
        arena
    }

    /// The names and bytes of the places of a list.
    fn listed(arena: &Arena, places: &Places, first: u8, second: u8) -> Vec<(usize, usize)> {
        let mut name = 0;
        places
            .of(first, second)
            .iter()
            .map(|&place| {
                let (at, offset) = arena.owner(name, place);
                name = at;
                (at, offset)
            })
            .collect()
    }

    #[test]
    fn a_piece_stands_in_the_list_of_its_first_two_bytes() {
        let arena = arena(&["ab cab", "c\u{1f}45", "αβ.x", "ab\u{1f}x", "q"]);
        let places = Places::new(&arena);
        let of = |first, second| listed(&arena, &places, first, second);
        // Only where a piece starts, and in the order of the names.
        assert_eq!(of(b'a', b'b'), [(0, 0), (3, 0)]);
        assert_eq!(of(b'c', b'a'), [(0, 3)]);
        // A piece of one byte before another of its word: the mark is passed
        // over, and the piece also ends there.
        assert_eq!(of(b'c', b'4'), [(1, 0)]);
        assert_eq!(of(b'c', 0), [(1, 0)]);
        assert_eq!(of(b'4', b'5'), [(1, 2)]);
        // The bytes of one letter of two.
        assert_eq!(of(0xCE, 0xB1), [(2, 0)]);
        // A word ends before a sign, before the next name, and at the end of the
        // arena.
        assert_eq!(of(b'x', 0), [(2, 5), (3, 3)]);
        assert_eq!(of(b'q', 0), [(4, 0)]);
        // A longer piece does not end after its first byte.
        assert!(of(b'a', 0).is_empty());
        assert_eq!(places.places.len(), 10);
    }

    #[test]
    fn a_place_is_found_in_its_name_from_any_name_before_it() {
        let names: Vec<String> = (0..40).map(|number| "x".repeat(number % 4)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let arena = arena(&names);
        assert_eq!(arena.len(), 40);
        assert_eq!(arena.names().collect::<Vec<_>>(), names);
        let mut place = 0_u32;
        for (at, name) in names.iter().enumerate() {
            for offset in 0..name.len() {
                for from in 0..=at {
                    assert_eq!(arena.owner(from, place), (at, offset), "from {from}");
                }
                place += 1;
            }
            // The byte after the name.
            place += 1;
        }
    }
}
