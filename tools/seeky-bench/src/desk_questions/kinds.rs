//! How each kind of question is made from one file (SPEC-0004-R30, R31). Each
//! function says what a person does. It returns a draft with one or more
//! wordings, of different lengths; the second pass drops the wordings that
//! some other file also answers.

use super::census::{self, Census, Language};
use super::words::{self, HashKeySet, key, letters, mix};
use super::{DeskFile, FileKind};
use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Folders with more files than this say nothing about one of them.
const LARGEST_FOLDER: u32 = 1_500;
/// A longer sentence or line is more than a person has in view at once.
const PLACE_WORDS: usize = 40;

/// Which other files may not have the words of a question.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Rule {
    /// No file outside the target families, in one name or one passage.
    Family,
    /// As `Family`, and no file outside them that has the two parts in two
    /// places: the words of the name or title together, and the words of the
    /// detail together in a passage. Another version of the target has them
    /// so.
    Spread,
    /// No other file, not even a copy, in its folders, name, and text.
    File,
    /// As `Family`, among the files with the extension of the target.
    Extension,
    /// As `Family`, unless the file has the word after the minus.
    Minus,
}

/// A word of the question that another file is searched for. The second key is
/// the same word in the other number.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Slot(pub(super) [u64; 2]);

impl Slot {
    const fn of(word: u64) -> Self {
        Self([word, word])
    }
}

/// The search for the word after the minus.
#[derive(Default)]
pub(super) struct Minus {
    /// Words of the target family, which the word may not be.
    pub(super) target: Rc<HashKeySet>,
    /// Words that every file with the two words has; `None` before the first.
    pub(super) options: Option<BTreeMap<u64, String>>,
    /// Words of the file that is read now.
    pub(super) pending: BTreeMap<u64, String>,
}

/// The passage of a code and the part of it that has the number; `None` for a
/// code of the name.
type Spot<'a> = Option<(usize, &'a str)>;

/// One wording of a question.
pub(super) struct Variant {
    /// The slots that the question has.
    pub(super) mask: u32,
    pub(super) text: String,
    pub(super) alive: bool,
    /// A passage of a file that is no target has the words: of another
    /// extension for `Rule::Extension`, any for `Rule::Minus`.
    pub(super) elsewhere: bool,
    pub(super) minus: Option<Box<Minus>>,
    /// Of `Rule::Spread`: the last file read that has the words of the name or
    /// title together, and the last one that has the words of the detail
    /// together; 0 for none.
    pub(super) parts: [u32; 2],
    /// The passage that has the words, when one has them.
    pub(super) passage: Option<usize>,
}

pub(super) struct Draft {
    pub(super) rule: Rule,
    /// Every file with the folded name of this one is a target.
    pub(super) by_stem: bool,
    pub(super) slots: Vec<Slot>,
    /// Of `Rule::Spread`: the slots of the words of the detail.
    pub(super) detail: u32,
    pub(super) variants: Vec<Variant>,
    /// The passage of the wordings that are added now.
    passage: Option<usize>,
}

impl Draft {
    fn new(rule: Rule) -> Self {
        Self {
            rule,
            by_stem: false,
            slots: Vec::new(),
            detail: 0,
            variants: Vec::new(),
            passage: None,
        }
    }

    fn at(mut self, passage: usize) -> Self {
        self.passage = Some(passage);
        self
    }

    /// The bits of these words in the masks; a new word gets the next one.
    fn mask(&mut self, search: impl IntoIterator<Item = Slot>) -> u32 {
        let mut mask = 0_u32;
        for slot in search {
            let at = self.slots.iter().position(|seen| *seen == slot);
            let at = at.unwrap_or_else(|| {
                self.slots.push(slot);
                self.slots.len() - 1
            });
            // A draft has a handful of words; more than 32 cannot happen.
            mask |= 1_u32.checked_shl(at as u32).unwrap_or(0);
        }
        mask
    }

    /// Add a wording. `text` is what is typed, `search` the words that another
    /// file must have to answer it too.
    fn wording(&mut self, text: String, search: impl IntoIterator<Item = Slot>) {
        let mask = self.mask(search);
        if mask != 0 && self.variants.iter().all(|seen| seen.text != text) {
            self.variants.push(Variant {
                mask,
                text,
                alive: true,
                elsewhere: false,
                minus: None,
                parts: [0; 2],
                passage: self.passage,
            });
        }
    }

    /// A wording of plain words: all of them are searched for.
    fn plain(&mut self, typed: &[&str]) {
        self.wording(join(typed), typed.iter().map(|word| Slot::of(key(word))));
    }

    /// A search for files that have all these words in one name or passage.
    pub(super) fn sought(typed: &[&str]) -> Option<Self> {
        let mut draft = Self::new(Rule::Family);
        draft.plain(typed);
        draft.finish()
    }

    fn finish(self) -> Option<Self> {
        (!self.variants.is_empty()).then_some(self)
    }
}

/// The words in lower case, with the accents that the file has.
fn join(typed: &[&str]) -> String {
    typed
        .iter()
        .map(|word| word.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A word and its place in a text.
#[derive(Clone, Copy)]
struct Word<'a> {
    at: usize,
    text: &'a str,
}

/// The words that pass `keep` and that a person could type, each once, in
/// their order.
fn distinct<'a>(
    words: impl IntoIterator<Item = &'a str>,
    keep: impl Fn(&str) -> bool,
) -> Vec<Word<'a>> {
    let mut seen = HashKeySet::default();
    words
        .into_iter()
        .enumerate()
        .filter(|(_, word)| !words::is_random(word) && keep(word) && seen.insert(key(word)))
        .map(|(at, text)| Word { at, text })
        .collect()
}

/// The `count` longest words, in the order of the text.
fn longest<'a>(words: &[Word<'a>], count: usize) -> Vec<Word<'a>> {
    let mut chosen = words.to_vec();
    chosen.sort_by_key(|word| (Reverse(letters(word.text)), word.at));
    chosen.truncate(count);
    chosen.sort_by_key(|word| word.at);
    chosen
}

fn texts<'a>(words: &[Word<'a>]) -> Vec<&'a str> {
    words.iter().map(|word| word.text).collect()
}

/// Wordings of the `range` longest words.
fn longest_wordings(draft: &mut Draft, words: &[Word<'_>], range: std::ops::RangeInclusive<usize>) {
    let most = (*range.end()).min(words.len());
    for count in *range.start()..=most {
        draft.plain(&texts(&longest(words, count)));
    }
}

/// A sentence ends at a full stop before a space, or at an empty line. A plain
/// line end does not end it: the text of a page is wrapped.
fn sentences(passage: &str) -> impl Iterator<Item = &str> {
    passage
        .split("\n\n")
        .flat_map(|block| block.split("\r\n\r\n"))
        .flat_map(|block| block.split_inclusive(['.', '!', '?', ';']))
        // A stop inside a number or a name is no end of a sentence.
        .scan(None::<(usize, usize)>, move |open, part| {
            let start = part.as_ptr() as usize - passage.as_ptr() as usize;
            let from = open.map_or(start, |(from, _)| from);
            let end = start + part.len();
            let rest = &passage[end..];
            let inside = part.ends_with(['.', '!', '?', ';'])
                && rest.chars().next().is_some_and(|c| !c.is_whitespace());
            if inside {
                *open = Some((from, end));
                Some(None)
            } else {
                *open = None;
                Some(Some(&passage[from..end]))
            }
        })
        .flatten()
}

/// Where a person sees words together: a sentence, or a line of a file of data
/// or code and of a text without sentences. A long one is cut into pieces.
fn places(kind: FileKind, passage: &str) -> Vec<&str> {
    let lines =
        matches!(kind, FileKind::Data | FileKind::Code) || !passage.contains(['.', '!', '?', ';']);
    let whole: Vec<&str> = if lines {
        passage.lines().collect()
    } else {
        sentences(passage).collect()
    };
    let mut places = Vec::with_capacity(whole.len());
    for text in whole {
        let all: Vec<&str> = words::words(text).collect();
        let start = |word: &str| word.as_ptr() as usize - text.as_ptr() as usize;
        for piece in all.chunks(PLACE_WORDS) {
            if let [first, .., last] | [first @ last] = piece {
                places.push(&text[start(first)..start(last) + last.len()]);
            }
        }
    }
    places
}

/// One file as the kinds read it.
pub(super) struct View<'a, 'f> {
    pub(super) file: &'a DeskFile<'f>,
    pub(super) census: &'a Census,
    pub(super) language: Language,
    /// The language whose common words are no content words of the file.
    group: u64,
    /// From the seed of the set.
    pub(super) seed: u64,
    text: OnceCell<HashKeySet>,
}

impl<'a, 'f> View<'a, 'f> {
    pub(super) fn new(file: &'a DeskFile<'f>, census: &'a Census, seed: u64) -> Self {
        Self {
            file,
            census,
            language: Language::of(file.language),
            group: census::language_group(file.language),
            seed,
            text: OnceCell::new(),
        }
    }

    /// Keys of all words of the passages.
    fn text_keys(&self) -> &HashKeySet {
        self.text.get_or_init(|| {
            self.file
                .passages
                .iter()
                .flat_map(|passage| words::words(passage))
                .map(key)
                .collect()
        })
    }

    pub(super) fn has_text(&self) -> bool {
        !census::has_no_text(self.file.passages)
    }

    /// An order of the places of a file that only the seed and the family fix.
    fn order(&self, passage: usize, part: usize) -> u64 {
        let place = mix(self.seed ^ self.file.family) ^ passage as u64;
        mix(mix(place) ^ part as u64)
    }

    /// The passage that the seed picks among those that `found` accepts.
    fn pick_passage<T>(&self, found: impl Fn(usize, &'f str) -> Option<T>) -> Option<(usize, T)> {
        // In the seeded order, so that only the passages before the one that is
        // picked are read: a file can have thousands.
        let mut places: Vec<usize> = (0..self.file.passages.len()).collect();
        places.sort_by_cached_key(|at| self.order(*at, 0));
        places
            .into_iter()
            .find_map(|at| Some((at, found(at, self.file.passages[at])?)))
    }

    /// The place of a passage that the seed picks among those that `found`
    /// accepts.
    fn place_in<T>(
        &self,
        at: usize,
        passage: &'f str,
        found: impl Fn(&'f str) -> Option<T>,
    ) -> Option<T> {
        let mut places: Vec<(usize, &'f str)> = places(self.file.kind, passage)
            .into_iter()
            .enumerate()
            .collect();
        places.sort_by_cached_key(|(part, _)| self.order(at, part + 1));
        places.into_iter().find_map(|(_, place)| found(place))
    }

    /// The same in the passage that the seed picks among those with such a
    /// place.
    fn pick_place<T>(&self, found: impl Fn(usize, &'f str) -> Option<T>) -> Option<(usize, T)> {
        self.pick_passage(|at, passage| self.place_in(at, passage, |place| found(at, place)))
    }

    fn is_content(&self, word: &str) -> bool {
        self.census.is_content_word(word, self.group)
    }

    fn content(&self, text: &'f str) -> Vec<Word<'f>> {
        distinct(words::words(text), |word| self.is_content(word))
    }

    /// The content words of a place, each once, the nearest to the words from
    /// `first` to `last` first and not one of these. The one before wins a tie.
    fn nearest(&self, place: &[&'f str], first: usize, last: usize) -> Vec<Word<'f>> {
        let mut seen: HashKeySet = place[first..=last].iter().map(|word| key(word)).collect();
        let mut found: Vec<Word> = place
            .iter()
            .enumerate()
            .filter(|(_, word)| self.is_content(word))
            .map(|(at, text)| Word { at, text })
            .collect();
        found.sort_by_key(|word| {
            if word.at < first {
                (first - word.at, false)
            } else {
                (word.at.saturating_sub(last), true)
            }
        });
        found.retain(|word| seen.insert(key(word.text)));
        found
    }

    fn name_words(&self, least: usize) -> Vec<Word<'f>> {
        distinct(words::name_words(self.file.stem), |word| {
            word.chars().count() >= least && !words::is_function(key(word))
        })
    }

    fn name_letters(&self) -> Vec<Word<'f>> {
        let mut found = self.name_words(3);
        found.retain(|word| letters(word.text) >= 3);
        found
    }

    /// Wordings of up to `most` words of the name. One word alone is any of
    /// them that finds the file, which the second pass tells.
    fn by_name(words: &[Word<'_>], most: usize) -> Option<Draft> {
        let mut draft = Draft::new(Rule::Family);
        draft.by_stem = true;
        for word in words {
            draft.plain(&[word.text]);
        }
        longest_wordings(&mut draft, words, 2..=most);
        draft.finish()
    }

    /// A person remembers two or three words of the name of a file. One alone
    /// when it is rare.
    pub(super) fn name(&self) -> Option<Draft> {
        Self::by_name(&self.name_letters(), 3)
    }

    /// A person looks for a picture or an empty file by the words of its name.
    pub(super) fn no_text(&self) -> Option<Draft> {
        Self::by_name(&self.name_words(3), 4)
    }

    fn title_words(&self) -> Option<Vec<Word<'f>>> {
        let title = self.census.title(self.file)?;
        Some(self.content(title))
    }

    /// A person types the words of the title that they remember.
    pub(super) fn title(&self) -> Option<Draft> {
        let mut draft = Draft::new(Rule::Family).at(0);
        longest_wordings(&mut draft, &self.title_words()?, 2..=4);
        draft.finish()
    }

    /// A person types what they know of the name or title, and a detail that
    /// they remember from the middle of the file.
    fn and_detail(&self, known: &[Word<'f>]) -> Option<Draft> {
        let passages = self.file.passages;
        if passages.len() < 3 {
            return None;
        }
        let at = passages.len() / 2;
        let middle: HashKeySet = words::words(passages[at]).map(key).collect();
        let first: HashKeySet = words::words(passages[0]).map(key).collect();
        let known: Vec<Word> = known
            .iter()
            .filter(|word| !middle.contains(&key(word.text)))
            .copied()
            .collect();
        let known = longest(&known, 2);
        let detail = self.place_in(at, passages[at], |place| {
            let mut detail = self.content(place);
            detail.retain(|word| {
                let word = key(word.text);
                !first.contains(&word) && known.iter().all(|name| key(name.text) != word)
            });
            (detail.len() >= 2).then(|| texts(&longest(&detail, 2)))
        })?;
        let mut draft = Draft::new(Rule::Spread).at(at);
        draft.detail = draft.mask(detail.iter().map(|word| Slot::of(key(word))));
        for count in 1..=known.len() {
            let mut typed = texts(&longest(&known, count));
            typed.extend(&detail);
            draft.plain(&typed);
        }
        draft.finish()
    }

    pub(super) fn name_and_detail(&self) -> Option<Draft> {
        self.and_detail(&self.name_letters())
    }

    pub(super) fn title_and_detail(&self) -> Option<Draft> {
        self.and_detail(&self.title_words()?)
    }

    /// The word of the deepest folder above the file that says something about
    /// it, and that the file itself does not have.
    fn folder_word(&self) -> Option<&'f str> {
        let folders = self.file.folders;
        let paths: Vec<u64> = census::folder_paths(folders).collect();
        let own: HashKeySet = census::name_keys(self.file.stem).into_iter().collect();
        folders
            .iter()
            .zip(paths)
            .rev()
            .filter(|(_, path)| (2..=LARGEST_FOLDER).contains(&self.census.files_below(*path)))
            .find_map(|(folder, _)| {
                let mut found = distinct(words::name_words(folder), |word| {
                    let word_key = key(word);
                    letters(word) >= 4
                        && !words::is_function(word_key)
                        && !own.contains(&word_key)
                        && !self.text_keys().contains(&word_key)
                });
                found = longest(&found, 1);
                found.first().map(|word| word.text)
            })
    }

    /// A person remembers where the file is, and a word of its name or, when
    /// the name says nothing, of its text.
    pub(super) fn folder(&self) -> Option<Draft> {
        let folder = self.folder_word()?;
        let mut name = self.name_letters();
        name.retain(|word| key(word.text) != key(folder));
        let mut draft = Draft::new(Rule::File);
        if name.is_empty() {
            if !self.language.has_known_words() {
                return None;
            }
            let (at, content) = self.pick_place(|_, place| {
                let content = self.content(place);
                (content.len() >= 2).then_some(content)
            })?;
            let mut typed = vec![folder];
            typed.extend(texts(&longest(&content, 2)));
            draft.passage = Some(at);
            draft.plain(&typed);
            return draft.finish();
        }
        for count in 1..=name.len().min(2) {
            let mut typed = vec![folder];
            typed.extend(texts(&longest(&name, count)));
            draft.plain(&typed);
        }
        draft.finish()
    }

    /// A person wants one of several copies, and types what only that one has
    /// in its folders or name, with two words of the name or title.
    pub(super) fn copies(&self) -> Option<Draft> {
        let only_one = self.census.only_one_copy.get(&self.file.family)?;
        let places = self
            .file
            .folders
            .iter()
            .chain([&self.file.stem])
            .flat_map(|name| words::name_words(name));
        let only_here = distinct(places, |word| {
            let word_key = key(word);
            word.chars().count() >= 3
                && !words::is_function(word_key)
                && only_one.contains(&word_key)
                && !self.text_keys().contains(&word_key)
        });
        let only_here = longest(&only_here, 1).first()?.text;
        let mut about = self.name_letters();
        about.retain(|word| key(word.text) != key(only_here));
        let mut typed = texts(&longest(&about, 2));
        if typed.len() < 2
            && self.language.has_known_words()
            && let Some(mut title) = self.title_words()
        {
            title.retain(|word| {
                key(word.text) != key(only_here)
                    && typed.iter().all(|seen| key(seen) != key(word.text))
            });
            typed.extend(texts(&longest(&title, 2 - typed.len())));
        }
        if typed.is_empty() {
            return None;
        }
        typed.insert(0, only_here);
        let mut draft = Draft::new(Rule::File);
        draft.plain(&typed);
        draft.finish()
    }

    /// The place that a person remembers: a sentence or a line of 8 words or
    /// more, at least 72 % letters, and 5 or more content words.
    fn remembered_place(&self, first_allowed: bool) -> Option<(usize, &'f str)> {
        let mut best: Option<(u64, usize, &str)> = None;
        let skipped = usize::from(!first_allowed);
        for (at, passage) in self.file.passages.iter().enumerate().skip(skipped) {
            for (part, place) in places(self.file.kind, passage).into_iter().enumerate() {
                let order = self.order(at, part + 1);
                if best.is_some_and(|(seen, ..)| seen <= order) {
                    continue;
                }
                let (letters, all) = census::letter_share(place);
                if words::words(place).nth(7).is_some()
                    && letters * 100 >= all * 72
                    && self.content(place).len() >= 5
                {
                    best = Some((order, at, place));
                }
            }
        }
        best.map(|(_, at, place)| (at, place))
    }

    /// A person types the words of one place that they remember.
    fn remembered(&self, first_allowed: bool) -> Option<Draft> {
        let (at, place) = self.remembered_place(first_allowed)?;
        let mut draft = Draft::new(Rule::Family).at(at);
        longest_wordings(&mut draft, &self.content(place), 3..=5);
        draft.finish()
    }

    pub(super) fn content_words(&self) -> Option<Draft> {
        self.remembered(false)
    }

    /// The same for a scanned page, which is often the only one.
    pub(super) fn scan(&self) -> Option<Draft> {
        self.remembered(true)
    }

    /// The same for a file in Spanish, French, or German.
    pub(super) fn other_language(&self) -> Option<Draft> {
        self.remembered(true)
    }

    /// The other number of a word: known to the files, and not in the passage
    /// that the person remembers.
    fn swapped(&self, word: &str, passage: &HashKeySet) -> Option<String> {
        let language = if self.language == Language::English {
            "en"
        } else {
            "pt"
        };
        words::other_numbers(&word.to_lowercase(), language)
            .into_iter()
            .find(|form| self.census.is_known_word(form) && !passage.contains(&key(form)))
    }

    /// A person remembers the words, but not whether one or several.
    pub(super) fn number_swapped(&self) -> Option<Draft> {
        let (at, place) = self.remembered_place(false)?;
        let content = self.content(place);
        let passage: HashKeySet = words::words(self.file.passages[at]).map(key).collect();
        let wanted = 1 + (self.order(at, 0) & 1) as usize;
        let mut other: BTreeMap<usize, String> = BTreeMap::new();
        // Only words of the shortest wording, so that every wording has them.
        for word in longest(&content, 3) {
            if other.len() < wanted
                && let Some(form) = self.swapped(word.text, &passage)
            {
                other.insert(word.at, form);
            }
        }
        if other.is_empty() {
            return None;
        }
        let mut draft = Draft::new(Rule::Family).at(at);
        for count in 3..=5 {
            let chosen = longest(&content, count);
            let typed: Vec<&str> = chosen
                .iter()
                .map(|word| other.get(&word.at).map_or(word.text, String::as_str))
                .collect();
            let search = chosen
                .iter()
                .zip(&typed)
                .map(|(word, typed)| Slot([key(typed), key(word.text)]));
            draft.wording(join(&typed), search);
        }
        draft.finish()
    }

    /// A person types a piece of a sentence as it is said, with the articles
    /// and prepositions between the words: at most 7 words.
    pub(super) fn function_words(&self) -> Option<Draft> {
        let (at, place) = self.remembered_place(false)?;
        let all: Vec<&str> = words::words(place).collect();
        let content = self.content(place);
        let mut draft = Draft::new(Rule::Family).at(at);
        for count in 2..=4 {
            let best = content
                .windows(count)
                .filter_map(|window| {
                    let (from, to) = (window[0].at, window[count - 1].at);
                    let typed = &all[from..=to];
                    let small = |word: &&str| words::is_function(key(word));
                    let known = |word: &str| {
                        words::digits(word) == 0
                            && !words::is_random(word)
                            && self.census.is_known(key(word))
                    };
                    let fits = typed.len() <= 7
                        && typed.iter().any(small)
                        && typed.iter().all(|word| small(word) || known(word));
                    let length: usize = window.iter().map(|word| letters(word.text)).sum();
                    fits.then_some((length, Reverse(from), typed, window))
                })
                .max_by_key(|(length, from, ..)| (*length, *from));
            if let Some((.., typed, window)) = best {
                let search = window.iter().map(|word| Slot::of(key(word.text)));
                draft.wording(join(typed), search);
            }
        }
        draft.finish()
    }

    /// A number of 3 digits or more, or a word that no other family has.
    fn values(&self, passage: &'f str) -> Vec<Word<'f>> {
        let mut values = distinct(words::words(passage), |word| words::digits(word) >= 3);
        if values.is_empty() {
            values = distinct(words::words(passage), |word| {
                words::can_be_content(word) && !self.census.is_known(key(word))
            });
        }
        values
    }

    /// A person looks for a record in a data file: a value, and what it is
    /// about.
    pub(super) fn data(&self) -> Option<Draft> {
        let (at, (place, values)) = self.pick_place(|_, place| {
            if self.content(place).is_empty() {
                return None;
            }
            let values = self.values(place);
            (!values.is_empty()).then_some((place, values))
        })?;
        let value = *values.iter().min_by_key(|word| self.order(at, word.at))?;
        let all: Vec<&str> = words::words(place).collect();
        let near = self.nearest(&all, value.at, value.at);
        let mut draft = Draft::new(Rule::Family).at(at);
        for count in 1..=near.len().min(2) {
            let mut chosen = near[..count].to_vec();
            chosen.push(value);
            chosen.sort_by_key(|word| word.at);
            draft.plain(&texts(&chosen));
        }
        draft.finish()
    }

    /// Phrases of `length` words that stand side by side in the text, from a
    /// content word to a content word.
    fn phrases(&self, passage: &'f str, length: usize) -> Vec<Vec<&'f str>> {
        let all: Vec<&str> = words::words(passage).collect();
        let base = passage.as_ptr() as usize;
        let side_by_side = |pair: &[&str]| {
            let end = pair[0].as_ptr() as usize - base + pair[0].len();
            let start = pair[1].as_ptr() as usize - base;
            passage[end..start].chars().all(char::is_whitespace)
        };
        all.windows(length)
            .filter(|window| {
                self.is_content(window[0])
                    && self.is_content(window[length - 1])
                    && !window.iter().any(|word| words::is_random(word))
                    && window.windows(2).all(side_by_side)
            })
            .map(<[_]>::to_vec)
            .collect()
    }

    /// A person knows a phrase exactly, puts it in quotes, and adds a word.
    pub(super) fn quotes(&self) -> Option<Draft> {
        let (at, found) = self.pick_place(|at, place| {
            let content = self.content(place);
            let found: Vec<(Vec<&str>, &str)> = [2, 3]
                .into_iter()
                .filter_map(|length| {
                    let phrases = self.phrases(place, length);
                    let (_, phrase) = phrases
                        .into_iter()
                        .enumerate()
                        .min_by_key(|(part, _)| self.order(at, *part))?;
                    let in_phrase: HashKeySet = phrase.iter().map(|word| key(word)).collect();
                    let mut more = content.clone();
                    more.retain(|word| !in_phrase.contains(&key(word.text)));
                    let more = longest(&more, 1).first()?.text;
                    Some((phrase, more))
                })
                .collect();
            (!found.is_empty()).then_some(found)
        })?;
        let mut draft = Draft::new(Rule::Family).at(at);
        for (phrase, more) in found {
            let text = format!("\"{}\" {}", join(&phrase), more.to_lowercase());
            let search = phrase
                .iter()
                .filter(|word| !words::is_function(key(word)))
                .chain([&more])
                .map(|word| Slot::of(key(word)));
            draft.wording(text, search);
        }
        draft.finish()
    }

    /// Pairs of content words of one place, the longest first.
    fn pairs(&self) -> Option<(usize, Vec<[&'f str; 2]>)> {
        let (at, mut content) = self.pick_place(|_, place| {
            let content = self.content(place);
            (content.len() >= 2).then_some(content)
        })?;
        content.sort_by_key(|word| (letters(word.text), word.at));
        let last = content.len() - 1;
        let pairs = [(last, last - 1), (0, 1), (0, last)]
            .into_iter()
            .map(|(a, b)| {
                let mut pair = [content[a], content[b]];
                pair.sort_by_key(|word| word.at);
                [pair[0].text, pair[1].text]
            })
            .collect();
        Some((at, pairs))
    }

    /// A person types two words, and a third after a minus to leave out the
    /// other files that they know of. The third is found in the second pass.
    pub(super) fn minus(&self) -> Option<Draft> {
        let (at, pairs) = self.pairs()?;
        let mut target = self.text_keys().clone();
        for number in self.census.families.get(&self.file.family)? {
            if let Some(facts) = self.census.files.get(number) {
                target.extend(facts.name.iter().chain(&facts.folders));
            }
        }
        let target = Rc::new(target);
        let mut draft = Draft::new(Rule::Minus).at(at);
        for pair in pairs.iter().take(2) {
            draft.plain(pair);
        }
        for variant in &mut draft.variants {
            variant.minus = Some(Box::new(Minus {
                target: Rc::clone(&target),
                ..Minus::default()
            }));
        }
        draft.finish()
    }

    /// A person knows the kind of the file, and types it as a filter. Other
    /// kinds of files have the same words.
    pub(super) fn typed_filter(&self) -> Option<Draft> {
        let extension = self.file.extension;
        if extension.is_empty() {
            return None;
        }
        let (at, pairs) = self.pairs()?;
        let mut draft = Draft::new(Rule::Extension).at(at);
        for pair in pairs {
            let text = format!("{} ext:{extension}", join(&pair));
            draft.wording(text, pair.map(|word| Slot::of(key(word))));
        }
        draft.finish()
    }

    /// A person types the number of an invoice, a process, or a part.
    pub(super) fn code_number(&self) -> Option<Draft> {
        let name = codes(self.file.stem).map(|(_, code)| (None, code));
        let text = self
            .file
            .passages
            .iter()
            .enumerate()
            .flat_map(|(at, passage)| {
                codes(passage).map(move |(chunk, code)| (Some((at, chunk)), code))
            });
        let mut found: Vec<(u64, Spot<'f>, String)> = Vec::new();
        for (part, (of, code)) in name.chain(text).enumerate() {
            let order = self.order(of.map_or(0, |(at, _)| at + 1), part);
            if found.len() < 2 || found.iter().any(|(seen, ..)| order < *seen) {
                found.push((order, of, code));
                found.sort_by_key(|(order, ..)| *order);
                found.truncate(2);
            }
        }
        let lower = mix(self.seed ^ self.file.family) & 1 == 0;
        let mut draft = Draft::new(Rule::Family);
        for (_, of, code) in found {
            draft.passage = of.map(|(at, _)| at);
            let typed = if lower { code.to_lowercase() } else { code };
            let search: Vec<Slot> = words::words(&typed)
                .map(|word| Slot::of(key(word)))
                .collect();
            draft.wording(typed.clone(), search.iter().copied());
            let beside = of
                .filter(|_| self.language.has_known_words())
                .and_then(|(at, chunk)| self.beside(self.file.passages[at], chunk, &typed));
            if let Some(word) = beside {
                let text = format!("{} {typed}", word.to_lowercase());
                draft.wording(text, search.into_iter().chain([Slot::of(key(word))]));
            }
        }
        draft.finish()
    }

    /// The content word nearest to a code of a passage, in its place. `chunk`
    /// is the part of the passage with the number; a label may stand before it.
    fn beside(&self, passage: &'f str, chunk: &str, code: &str) -> Option<&'f str> {
        let from = chunk.as_ptr() as usize;
        let of_code = |word: &&str| (from..from + chunk.len()).contains(&(word.as_ptr() as usize));
        let label = words::words(code)
            .count()
            .saturating_sub(words::words(chunk).count());
        places(self.file.kind, passage)
            .into_iter()
            .find_map(|place| {
                let all: Vec<&str> = words::words(place).collect();
                let first = all.iter().position(of_code)?;
                let last = all.iter().rposition(of_code)?;
                let near = self.nearest(&all, first.saturating_sub(label), last);
                near.first().map(|word| word.text)
            })
    }
}

/// Tokens with 3 digits or more, and letters or separators: `E-1234`,
/// `2021.03.00417`, `NF-e 004512`. Each comes with the part of the text that
/// has the number. A number with one decimal point, or a range of such numbers,
/// is a measure and no code. A function word is no label: `em 1968` is a year.
fn codes(text: &str) -> impl Iterator<Item = (&str, String)> {
    const SEPARATORS: [char; 4] = ['-', '.', '/', '_'];
    text.split_whitespace()
        .map(|chunk| chunk.trim_matches(|c: char| !c.is_alphanumeric()))
        .scan("", |before, chunk| {
            let label = std::mem::replace(before, chunk);
            Some((label, chunk))
        })
        .filter_map(|(label, chunk)| {
            if words::digits(chunk) < 3
                || words::words(chunk).any(words::is_random)
                || !chunk
                    .chars()
                    .all(|c| c.is_alphanumeric() || SEPARATORS.contains(&c))
            {
                return None;
            }
            if chunk.chars().any(|c| !c.is_ascii_digit()) {
                let only_number = chunk
                    .chars()
                    .all(|c| c.is_ascii_digit() || SEPARATORS.contains(&c));
                let points = chunk
                    .split(['-', '/'])
                    .map(|part| part.matches('.').count());
                let measure = only_number && points.max() == Some(1);
                return (!measure).then(|| (chunk, chunk.to_string()));
            }
            // A number alone is a code after its short label.
            let is_label = (2..=6).contains(&label.chars().count())
                && label.chars().any(char::is_uppercase)
                && !words::is_function(key(label))
                && label
                    .chars()
                    .all(|c| c.is_alphabetic() || SEPARATORS.contains(&c));
            is_label.then(|| (chunk, format!("{label} {chunk}")))
        })
}

#[cfg(test)]
mod tests {
    use super::codes;

    #[test]
    fn a_measure_and_a_number_after_a_function_word_are_no_codes() {
        let found = |text: &str| -> Vec<String> { codes(text).map(|(_, code)| code).collect() };
        for code in [
            "2014-01-16",
            "20140904_231402",
            "2021.03.00417",
            "123.456.789-00",
            "12.345.678/0001-90",
            "0801234-56.2019.8.26.0100",
            "E-1234",
            "ADR-0027",
            "scan3005",
            "v1.250",
            "NF 1962",
        ] {
            assert_eq!(found(code), [code], "{code} is a code");
        }
        for text in [
            "0.59",
            "53.6",
            "0.18-0.76",
            "1.00-9.91",
            "12.50/13.75",
            "(0.125).",
            "Em 1962",
            "em 1968",
            "Of 2021",
        ] {
            assert_eq!(found(text), [""; 0], "{text} is no code");
        }
    }
}
