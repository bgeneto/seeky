//! The first pass: what the maker must know about all files before it can
//! make a question about one.

use super::words::{self, HashKeyMap, HashKeySet};
use super::{DeskFile, DeskSource, FileKind};
use crate::{Failure, Result};

/// The language of a file, as far as the maker cares.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Language {
    Portuguese,
    English,
    /// Spanish, French, or German.
    Other(&'static str),
    /// Any further language: its words are used only as names.
    Foreign(&'static str),
    Unknown,
}

impl Language {
    pub(super) fn of(tag: Option<&str>) -> Self {
        let Some(tag) = tag else { return Self::Unknown };
        let primary = tag.split(['-', '_']).next().unwrap_or(tag);
        match primary.to_ascii_lowercase().as_str() {
            "pt" => Self::Portuguese,
            "en" => Self::English,
            "es" => Self::Other("es"),
            "fr" => Self::Other("fr"),
            "de" => Self::Other("de"),
            "it" => Self::Foreign("it"),
            "nl" => Self::Foreign("nl"),
            "und" => Self::Unknown,
            _ => Self::Foreign("und"),
        }
    }

    /// Whether the rules of Portuguese and English words apply to the text.
    pub(super) const fn has_known_words(self) -> bool {
        matches!(self, Self::Portuguese | Self::English | Self::Unknown)
    }
}

/// The language of a file for the count of common words: the primary tag, so
/// `pt-BR` is `pt`. The files without a language are a group of their own.
pub(super) fn language_group(tag: Option<&str>) -> u64 {
    let primary = tag
        .and_then(|tag| tag.split(['-', '_']).next())
        .filter(|primary| !primary.eq_ignore_ascii_case("und"));
    words::key(primary.unwrap_or(""))
}

/// Fewer families than this say nothing about a word of a language.
const FEWEST_FAMILIES: u32 = 5;
/// Families without the word that each language gets for the choice of a
/// language: in a language of 40 families, one of them says little.
const FAMILIES_OF_DOUBT: u32 = 100;

/// What is kept of each file.
pub(super) struct FileFacts {
    pub(super) family: u64,
    pub(super) extension: Box<str>,
    /// Keys of the words of the name.
    pub(super) name: Box<[u64]>,
    /// Keys of the words of the folders above the file.
    pub(super) folders: Box<[u64]>,
}

#[derive(Default)]
pub(super) struct Census {
    /// Word to (last family seen, count of families). The count is exact for
    /// one and for "two or more", which is all that a rule may read: above
    /// that it depends on the order of the files.
    words: HashKeyMap<(u64, u32)>,
    /// A word that can be content, of one language, to (last family seen,
    /// count of families). Exact: the text of each family is counted once.
    in_texts: HashKeyMap<(u64, u32)>,
    /// Language to its families with text.
    text_families: HashKeyMap<u32>,
    /// Family and language whose text is counted: the copies of a family have
    /// the same text. A copy can have another language tag, so the family
    /// counts in each of its languages, and no file that comes first decides.
    counted: HashKeySet,
    pub(super) files: std::collections::BTreeMap<u32, FileFacts>,
    /// Folded stem to the numbers of the files that have it.
    pub(super) stems: HashKeyMap<Vec<u32>>,
    pub(super) families: HashKeyMap<Vec<u32>>,
    /// Of a family with copies, the words of names and folders that only one of
    /// the copies has.
    pub(super) only_one_copy: HashKeyMap<HashKeySet>,
    /// Folder path to the number of files below it.
    folders: HashKeyMap<u32>,
    /// Title line to (family, whether another family has it too).
    titles: HashKeyMap<(u64, bool)>,
    /// The files of each language that a question may be made from.
    pub(super) portuguese: usize,
    pub(super) english: usize,
    pub(super) unknown: usize,
}

impl Census {
    pub(super) fn take(source: &dyn DeskSource) -> Result<Self> {
        let mut census = Self::default();
        let mut duplicate = false;
        source.visit(&mut |file| duplicate |= !census.add(file))?;
        if duplicate {
            return Err(Failure::dataset(
                "desk questions: two files of the source have the same number",
            ));
        }
        census.compare_copies();
        Ok(census)
    }

    /// Once for each family: to do it for each copy costs the square of their
    /// number.
    fn compare_copies(&mut self) {
        for (family, numbers) in self.families.iter().filter(|(_, n)| n.len() > 1) {
            // Word to (the copy that has it, whether another has it too).
            let mut holders: HashKeyMap<(u32, bool)> = HashKeyMap::default();
            for number in numbers {
                let Some(facts) = self.files.get(number) else {
                    continue;
                };
                for word in facts.name.iter().chain(&facts.folders) {
                    let holder = holders.entry(*word).or_insert((*number, false));
                    holder.1 |= holder.0 != *number;
                }
            }
            holders.retain(|_, holder| !holder.1);
            self.only_one_copy
                .insert(*family, holders.into_keys().collect());
        }
    }

    /// Returns `false` when the number of the file is taken.
    fn add(&mut self, file: &DeskFile<'_>) -> bool {
        if self.files.contains_key(&file.number) {
            return false;
        }
        if file.may_be_asked_about {
            match Language::of(file.language) {
                Language::Portuguese => self.portuguese += 1,
                Language::English => self.english += 1,
                Language::Unknown => self.unknown += 1,
                Language::Other(_) | Language::Foreign(_) => {}
            }
        }
        for word in words::name_words(file.stem)
            .into_iter()
            .chain(words::words(file.stem))
        {
            count(&mut self.words, words::key(word), file.family);
        }
        let language = language_group(file.language);
        let first =
            !has_no_text(file.passages) && self.counted.insert(words::mix(file.family ^ language));
        if first {
            *self.text_families.entry(language).or_default() += 1;
        }
        for passage in file.passages {
            for word in words::words(passage) {
                let key = words::key(word);
                count(&mut self.words, key, file.family);
                if first && words::has_content_form(word) && !words::is_function(key) {
                    let in_language = words::mix(key ^ language);
                    count(&mut self.in_texts, in_language, file.family);
                }
            }
        }

        let stem = words::key(file.stem);
        self.stems.entry(stem).or_default().push(file.number);
        self.families
            .entry(file.family)
            .or_default()
            .push(file.number);
        for path in folder_paths(file.folders) {
            *self.folders.entry(path).or_default() += 1;
        }
        if file.kind == FileKind::Document {
            for line in title_lines(file.passages) {
                let title = words::sequence_key(words::words(line));
                let seen = self.titles.entry(title).or_insert((file.family, false));
                seen.1 |= seen.0 != file.family;
            }
        }
        self.files.insert(
            file.number,
            FileFacts {
                family: file.family,
                extension: file.extension.into(),
                name: name_keys(file.stem).into(),
                folders: folder_keys(file.folders).into(),
            },
        );
        true
    }

    /// How common a word is. Only for the choice of what to look up first.
    pub(super) fn families_with(&self, word: u64) -> u32 {
        self.words.get(&word).map_or(0, |seen| seen.1)
    }

    /// A word that only one family has is often garbage.
    pub(super) fn is_known(&self, word: u64) -> bool {
        self.families_with(word) >= 2
    }

    /// A word that the files know: it can be content, and two families have
    /// it.
    pub(super) fn is_known_word(&self, word: &str) -> bool {
        words::can_be_content(word) && self.is_known(words::key(word))
    }

    /// A content word of a file of this language: known, and not common in the
    /// language. A word of more than one family in ten says little about one.
    pub(super) fn is_content_word(&self, word: &str, language: u64) -> bool {
        if !self.is_known_word(word) {
            return false;
        }
        let (with, all) = self.in_language(words::key(word), language);
        with < FEWEST_FAMILIES || u64::from(with) * 10 <= u64::from(all)
    }

    /// The share of the families of a language that have the word in their
    /// text, too low for a language with few families, and 0 for one with too
    /// few to say.
    pub(super) fn share(&self, word: u64, language: u64) -> f64 {
        let (with, all) = self.in_language(word, language);
        if all < FEWEST_FAMILIES {
            return 0.0;
        }
        f64::from(with) / f64::from(all + FAMILIES_OF_DOUBT)
    }

    /// The families of a language that have the word, and all its families.
    fn in_language(&self, word: u64, language: u64) -> (u32, u32) {
        let in_language = words::mix(word ^ language);
        (
            self.in_texts.get(&in_language).map_or(0, |seen| seen.1),
            self.text_families.get(&language).copied().unwrap_or(0),
        )
    }

    /// The files below the folder that the first `depth` names lead to.
    pub(super) fn files_below(&self, path: u64) -> u32 {
        self.folders.get(&path).copied().unwrap_or(0)
    }

    /// The title of a document: the first of its first lines that has the form
    /// of a title and that no other family has.
    pub(super) fn title<'a>(&self, file: &DeskFile<'a>) -> Option<&'a str> {
        if file.kind != FileKind::Document {
            return None;
        }
        title_lines(file.passages).find(|line| {
            let content = words::words(line).filter(|w| self.is_known_word(w)).count();
            (3..=9).contains(&content)
                && self
                    .titles
                    .get(&words::sequence_key(words::words(line)))
                    .is_some_and(|seen| !seen.1)
        })
    }
}

/// Count a word of a family. The count is exact above one only when the words
/// of a family come together.
fn count(seen: &mut HashKeyMap<(u64, u32)>, word: u64, family: u64) {
    let seen = seen.entry(word).or_insert((family, 1));
    if seen.0 != family {
        *seen = (family, seen.1.saturating_add(1));
    }
}

/// The lines of the first passage that have the form of a title: among the
/// first 6 that are not empty, at most 16 words, more than 75 % letters, and no
/// word over [`words::LONGEST_WORD`] characters.
fn title_lines<'a>(passages: &[&'a str]) -> impl Iterator<Item = &'a str> {
    passages
        .first()
        .copied()
        .unwrap_or("")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(6)
        .filter(|line| {
            let mut count = 0;
            let short = words::words(line).all(|word| {
                count += 1;
                word.chars().count() <= words::LONGEST_WORD
            });
            let (letters, all) = letter_share(line);
            short && count <= 16 && letters * 4 > all * 3
        })
}

/// Letters, and all characters that are not white space.
pub(super) fn letter_share(text: &str) -> (usize, usize) {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .fold((0, 0), |(letters, all), c| {
            (letters + usize::from(c.is_alphabetic()), all + 1)
        })
}

pub(super) fn name_keys(stem: &str) -> Vec<u64> {
    words::name_words(stem)
        .into_iter()
        .chain(words::words(stem))
        .map(words::key)
        .collect()
}

pub(super) fn folder_keys(folders: &[&str]) -> Vec<u64> {
    folders.iter().flat_map(|name| name_keys(name)).collect()
}

/// One key for each folder above a file, from the root down.
pub(super) fn folder_paths<'a>(folders: &'a [&str]) -> impl Iterator<Item = u64> + 'a {
    folders.iter().scan(0_u64, |path, name| {
        *path = words::mix(path.rotate_left(23) ^ words::key(name));
        Some(*path)
    })
}

/// Whether a file has no text.
pub(crate) fn has_no_text(passages: &[&str]) -> bool {
    passages.iter().all(|passage| passage.trim().is_empty())
}
