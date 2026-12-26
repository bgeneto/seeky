//! What a word is, and which words a person would type (SPEC-0004-R31).
//!
//! On purpose apart from the engine: a build with other rules for words must
//! get the same questions, or its answers could not be compared.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::LazyLock;

/// A map keyed by a value that is already a good hash.
pub(super) type HashKeyMap<V> = HashMap<u64, V, BuildHasherDefault<KeyHasher>>;
/// A set of values that are already good hashes.
pub(super) type HashKeySet = HashSet<u64, BuildHasherDefault<KeyHasher>>;

/// Passes a 64-bit hash through: hashing it again costs time over a whole index.
#[derive(Default)]
pub(super) struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(*byte);
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = value;
    }
}

/// Spreads the bits of a value (the `splitmix64` finalizer).
pub(super) const fn mix(value: u64) -> u64 {
    let mut value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

/// The marks of a decomposed accented letter. They are part of their word.
const fn is_mark(character: char) -> bool {
    matches!(character, '\u{0300}'..='\u{036f}')
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || is_mark(character)
}

/// The runs of letters and digits of a text.
pub(super) fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character| !is_word_character(character))
        .map(|word| word.trim_start_matches(is_mark))
        .filter(|word| !word.is_empty())
}

/// A lower-case letter without its accent, for the Latin letters of the
/// languages of the questions.
const fn without_accent(character: char) -> char {
    match character {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

/// The identity of a word without regard to case and accents.
pub(super) fn key(word: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut add = |character: char| {
        hash = (hash ^ u64::from(u32::from(character))).wrapping_mul(0x0100_0000_01b3);
    };
    for character in word.chars() {
        if character.is_ascii() {
            add(character.to_ascii_lowercase());
        } else if !is_mark(character) {
            for lower in character.to_lowercase().filter(|lower| !is_mark(*lower)) {
                add(without_accent(lower));
            }
        }
    }
    mix(hash)
}

/// The identity of a sequence of words, in their order.
pub(super) fn sequence_key<'a>(words: impl Iterator<Item = &'a str>) -> u64 {
    words.fold(0, |hash, word| mix(hash.rotate_left(17) ^ key(word)))
}

pub(super) fn letters(word: &str) -> usize {
    word.chars().filter(|c| c.is_alphabetic()).count()
}

pub(super) fn digits(word: &str) -> usize {
    word.chars().filter(char::is_ascii_digit).count()
}

/// Articles, prepositions, conjunctions, and pronouns of Portuguese and
/// English. This is the list of the maker, not the list of the engine: the
/// engine is what the questions measure.
const FUNCTION_WORDS: &str = "\
o a os as um uma uns umas de do da dos das em no na nos nas num numa nuns numas \
por pelo pela pelos pelas para pra com sem sob sobre entre até ate após desde contra perante \
ante trás durante mediante conforme segundo \
e ou mas nem que se como porque pois quando enquanto embora porém porem contudo todavia \
portanto logo caso \
eu tu ele ela nós nos vós eles elas me te lhe lhes mim ti si você voce vocês voces \
meu minha meus minhas teu tua teus tuas seu sua seus suas nosso nossa nossos nossas \
este esta estes estas esse essa esses essas aquele aquela aqueles aquelas isto isso aquilo \
deste desta destes destas desse dessa desses dessas daquele daquela neste nesta nestes nestas \
nesse nessa nesses nessas naquele naquela quem qual quais cujo cuja cujos cujas onde \
ao aos à às lo la los las \
the an and or but nor so yet if then than that this these those \
of to in on at by for with without from into onto over under between among through during \
before after about against upon within toward towards per via \
as because while when where whereas although though unless until since whether \
i you he she it we they him her us them my your his its our their mine yours hers ours theirs \
who whom whose which what there here each any some such \
algum alguma alguns algumas nenhum nenhuma todo toda todos todas tudo nada algo alguém ninguém \
outro outra outros outras muito muita muitos muitas pouco pouca cada qualquer quaisquer \
mesmo mesma mesmos mesmas \
all both few many other another every none nothing something anything everything";

static FUNCTION_KEYS: LazyLock<HashKeySet> =
    LazyLock::new(|| FUNCTION_WORDS.split_whitespace().map(key).collect());

pub(super) fn is_function(word_key: u64) -> bool {
    FUNCTION_KEYS.contains(&word_key)
}

/// [`is_function`] for a word, without regard to case and accents.
pub(crate) fn is_function_word(word: &str) -> bool {
    is_function(key(word))
}

/// A longer word is no word of a title, and nobody types it.
pub(super) const LONGEST_WORD: usize = 22;

/// A word that nobody types: a very long one, or a hash or a key of letters and
/// digits. A code like `E5944` or a name like `relatorio2023` is not one.
pub(super) fn is_random(word: &str) -> bool {
    let length = word.chars().count();
    let changes = word
        .chars()
        .zip(word.chars().skip(1))
        .filter(|(a, b)| {
            (a.is_alphabetic() && b.is_ascii_digit()) || (a.is_ascii_digit() && b.is_alphabetic())
        })
        .count();
    length > LONGEST_WORD
        || (length >= 4 && changes >= 2 && word.chars().all(|c| c.is_ascii_hexdigit()))
        || (length >= 12 && changes >= 3)
}

/// 4 to 18 letters and no digit: such a word is never a random one.
pub(super) fn has_content_form(word: &str) -> bool {
    (4..=18).contains(&letters(word)) && word.chars().all(|c| c.is_alphabetic() || is_mark(c))
}

/// A word that can be a content word: it has the form and is no function word.
pub(super) fn can_be_content(word: &str) -> bool {
    has_content_form(word) && !is_function(key(word))
}

/// The words of a file name. `relatorioFinal` also gives `relatorio` and
/// `Final`.
pub(super) fn name_words(stem: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    for word in words(stem) {
        let mut start = 0;
        let mut previous_small = false;
        for (at, character) in word.char_indices() {
            if previous_small && character.is_uppercase() {
                parts.push(&word[start..at]);
                start = at;
            }
            previous_small = character.is_lowercase();
        }
        parts.push(&word[start..]);
    }
    parts
}

/// The forms that a lower-case word may have in the other number. The caller
/// keeps the one that the files know, so a wrong rule gives nothing.
pub(super) fn other_numbers(word: &str, language: &str) -> Vec<String> {
    // (ending of the word, ending of the other form)
    let rules: &[(&str, &str)] = if language == "en" {
        &[
            ("ies", "y"),
            ("y", "ies"),
            ("ches", "ch"),
            ("shes", "sh"),
            ("sses", "ss"),
            ("xes", "x"),
            ("s", ""),
            ("ch", "ches"),
            ("sh", "shes"),
            ("ss", "sses"),
            ("x", "xes"),
            ("", "s"),
        ]
    } else {
        &[
            ("ões", "ão"),
            ("ães", "ão"),
            ("ão", "ões"),
            ("ão", "ães"),
            ("ais", "al"),
            ("al", "ais"),
            ("éis", "el"),
            ("el", "éis"),
            ("óis", "ol"),
            ("ol", "óis"),
            ("is", "il"),
            ("il", "is"),
            ("ns", "m"),
            ("m", "ns"),
            ("res", "r"),
            ("zes", "z"),
            ("ses", "s"),
            ("s", ""),
            ("r", "res"),
            ("z", "zes"),
            ("", "s"),
        ]
    };
    rules
        .iter()
        .filter_map(|(ending, other)| {
            let base = word.strip_suffix(ending)?;
            Some(format!("{base}{other}"))
        })
        .filter(|form| form != word)
        .collect()
}
