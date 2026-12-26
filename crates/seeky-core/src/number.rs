//! The singular and the plural of a Portuguese or English word (ADR-0109,
//! SPEC-0010-R79).
//!
//! One table of endings and one of exceptions, both over folded text. The
//! accents of the word as typed are read too: `mês` is a singular although it
//! ends in `s`. A form that no word has is harmless, because a form matches
//! only a word that is equal to it.

use crate::function_words::is_function_word;
use crate::{fold, nfc};

/// The words whose other number no ending gives, and the words to which an
/// ending would give a wrong one. A group holds the forms of one word; a word
/// that is alone in its group has no other form.
const EXCEPTIONS: &[&[&str]] = &[
    &["mao", "maos"],
    &["mae", "maes"],
    &["cao", "caes"],
    &["pao", "paes"],
    &["indice", "indices", "index"],
    &["mal", "males"],
    &["consul", "consules"],
    &["mel", "meles"],
    &["gol", "gols", "goles"],
    &["carater", "caracteres"],
    &["fez"],
    &["pos"],
    &["caos"],
    &["soar"],
    &["jul"],
    &["jan"],
    &["min"],
    &["mor"],
    &["far"],
    &["val"],
    &["pires"],
    &["news"],
    &["man", "men"],
    &["woman", "women"],
    &["child", "children"],
    &["person", "people", "persons"],
    &["foot", "feet"],
    &["tooth", "teeth"],
    &["mouse", "mice"],
    &["analysis", "analyses"],
    &["matrix", "matrices"],
    &["criterion", "criteria"],
    &["life", "lives"],
    &["leaf", "leaves"],
    &["half", "halves"],
];

/// Words that are no function words of the search, because they are also names
/// and content words, but that no ending turns into another word.
const NO_NUMBER: [&str; 3] = ["sao", "sem", "tem"];

/// Letters that are folded for matching but are letters of their own. No
/// Portuguese or English plural is made from a word that has one.
const FOREIGN_LETTERS: [char; 6] = ['æ', 'œ', 'ß', 'ø', 'đ', 'ł'];

/// The shortest word that has, or is, another number.
const MIN_LETTERS: usize = 3;

/// Whether a folded word is one that has no number and is no other word's.
fn is_closed(folded: &str) -> bool {
    is_function_word(folded) || NO_NUMBER.contains(&folded)
}

/// The singular and the plural of a word as typed, folded. The word itself is
/// not among them. A short word, a function word, and a word with anything but
/// Latin letters have none.
#[must_use]
pub fn other_numbers(word: &str) -> Vec<String> {
    let typed = nfc(word).to_lowercase();
    let folded = fold(&typed);
    if folded.len() < MIN_LETTERS
        || !folded.bytes().all(|byte| byte.is_ascii_lowercase())
        || typed.contains(FOREIGN_LETTERS)
        || is_closed(&folded)
    {
        return Vec::new();
    }
    if let Some(group) = EXCEPTIONS.iter().find(|g| g.contains(&folded.as_str())) {
        return group
            .iter()
            .filter(|form| **form != folded)
            .map(|form| (*form).to_string())
            .collect();
    }
    let forms = if folded.ends_with('s') {
        of_a_word_in_s(&typed, &folded)
    } else {
        of_a_singular(&folded)
    };
    let mut kept: Vec<String> = Vec::with_capacity(forms.len());
    for form in forms {
        if form.len() >= MIN_LETTERS && form != folded && !is_closed(&form) && !kept.contains(&form)
        {
            kept.push(form);
        }
    }
    kept
}

/// `word` without its last `letters`, followed by `ending`. The word is ASCII.
fn replace_end(word: &str, letters: usize, ending: &str) -> String {
    format!("{}{ending}", &word[..word.len() - letters])
}

/// The forms of a word that ends in `s`: most often a plural, sometimes a
/// singular (`mês`, `país`).
fn of_a_word_in_s(typed: &str, folded: &str) -> Vec<String> {
    if folded.ends_with("ss") {
        return vec![replace_end(folded, 0, "es")];
    }
    let without_s = replace_end(folded, 1, "");
    // An accent on the last syllable: the word is a singular already.
    let stressed = ["ês", "és", "ás", "ís", "ós", "ús"]
        .iter()
        .any(|end| typed.ends_with(end));
    let mut forms = if !stressed {
        singulars(typed, folded, without_s)
    } else if typed.ends_with("ís") {
        Vec::new()
    } else {
        vec![without_s]
    };
    // It may be a singular whose plural adds `es`: written without its accent,
    // as `mes`, or one of the words that have none to lose.
    let may_be_singular = stressed
        || (typed == folded
            && folded[..folded.len() - 1].ends_with(['a', 'e', 'i', 'o', 'u'])
            && !["os", "as", "oes", "aes", "ais", "eis"]
                .iter()
                .any(|end| folded.ends_with(end)))
        || matches!(folded, "pais" | "gas" | "mas");
    if may_be_singular {
        forms.push(replace_end(folded, 0, "es"));
    }
    forms
}

/// The singulars that a plural ending may come from.
fn singulars(typed: &str, folded: &str, without_s: String) -> Vec<String> {
    let ends = |endings: &[&str]| endings.iter().any(|end| folded.ends_with(end));
    let change = |letters: usize, ending: &str| replace_end(folded, letters, ending);
    if ends(&["oes", "aes", "aos"]) {
        vec![change(3, "ao")]
    } else if ends(&["ns"]) {
        vec![change(2, "m"), without_s]
    } else if ends(&["eis"]) {
        // `-éis` comes from `-el` (papéis), `-eis` also from `-il` (répteis).
        let mut forms = vec![change(2, "l")];
        if !typed.ends_with("éis") {
            forms.push(change(3, "il"));
        }
        forms.push(without_s);
        forms
    } else if ends(&["ais", "ois", "uis"]) {
        vec![change(2, "l"), without_s]
    } else if ends(&["is"]) {
        vec![change(1, "l"), without_s]
    } else if ends(&["ies"]) {
        vec![without_s, change(3, "y")]
    } else if ends(&["res", "zes", "ses", "nes", "xes", "ches", "shes"]) {
        vec![change(2, ""), without_s]
    } else {
        vec![without_s]
    }
}

/// The plurals that a singular may have.
fn of_a_singular(folded: &str) -> Vec<String> {
    let change = |letters: usize, ending: &str| replace_end(folded, letters, ending);
    let add = |ending: &str| replace_end(folded, 0, ending);
    if folded.ends_with("ao") {
        return vec![change(2, "oes"), change(2, "aes"), change(2, "aos")];
    }
    let [.., before_last, last] = *folded.as_bytes() else {
        return Vec::new();
    };
    match last {
        b'a' | b'e' | b'i' | b'o' | b'u' => vec![add("s")],
        b'l' => {
            let mut forms = vec![change(1, "is")];
            if before_last == b'i' {
                forms.push(change(1, "s"));
                forms.push(change(2, "eis"));
            }
            forms.push(add("s"));
            // Spanish: animal, animales.
            forms.push(add("es"));
            forms
        }
        b'm' => vec![change(1, "ns"), add("s")],
        b'r' | b'z' | b'n' => vec![add("es"), add("s")],
        b'y' if !b"aeiou".contains(&before_last) => vec![change(1, "ies")],
        b'x' => vec![add("es")],
        _ if folded.ends_with("ch") || folded.ends_with("sh") => vec![add("es")],
        _ => vec![add("s")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether one of the two words gives the other as a form.
    fn gives(from: &str, to: &str) -> bool {
        fold(from) == fold(to) || other_numbers(from).contains(&fold(to))
    }

    /// The pairs of a grammar table, then the hard ones.
    const PAIRS: &[(&str, &str)] = &[
        ("sala", "salas"),
        ("animal", "animais"),
        ("papel", "papéis"),
        ("farol", "faróis"),
        ("homem", "homens"),
        ("flor", "flores"),
        ("pão", "pães"),
        ("coração", "corações"),
        ("cidadão", "cidadãos"),
        ("mal", "males"),
        ("lápis", "lápis"),
        ("mão", "mãos"),
        ("mãe", "mães"),
        ("cão", "cães"),
        ("alemão", "alemães"),
        ("irmão", "irmãos"),
        ("reunião", "reuniões"),
        ("mês", "meses"),
        ("país", "países"),
        ("pai", "pais"),
        ("gás", "gases"),
        ("português", "portugueses"),
        ("herói", "heróis"),
        ("réptil", "répteis"),
        ("fácil", "fáceis"),
        ("funil", "funis"),
        ("barril", "barris"),
        ("imóvel", "imóveis"),
        ("azul", "azuis"),
        ("sol", "sóis"),
        ("caráter", "caracteres"),
        ("cônsul", "cônsules"),
        ("juiz", "juízes"),
        ("luz", "luzes"),
        ("item", "itens"),
        ("álbum", "álbuns"),
        ("hífen", "hifens"),
        ("índice", "índices"),
        ("nível", "níveis"),
        ("órgão", "órgãos"),
        ("vez", "vezes"),
        ("analysis", "analyses"),
        ("box", "boxes"),
        ("city", "cities"),
        ("child", "children"),
        ("person", "people"),
        ("index", "indices"),
        ("matrix", "matrices"),
        ("leaf", "leaves"),
        ("foot", "feet"),
        ("class", "classes"),
        ("process", "processes"),
        ("man", "men"),
        ("criterion", "criteria"),
        ("policy", "policies"),
    ];

    #[test]
    fn the_plural_table_of_the_plan_holds_both_ways() {
        // SPEC-0010-R79: with the accents of the word and without them.
        let mut missed = Vec::new();
        for (one, many) in PAIRS {
            for (from, to) in [(one, many), (many, one)] {
                for typed in [(*from).to_string(), fold(from)] {
                    if !gives(&typed, to) {
                        missed.push(format!("{typed} -> {to}: {:?}", other_numbers(&typed)));
                    }
                }
            }
        }
        assert!(missed.is_empty(), "{missed:#?}");
    }

    #[test]
    fn words_that_only_look_alike_stay_apart() {
        // SPEC-0010-R79: the first word of a pair does not give the second.
        let pairs = "mal/mais el/eles del/deles l/is mão/mães mail/mais el/eis ão/ões \
                     fez/fezes soar/soares pós/poses jul/jules jan/janes us/uses min/mines \
                     ter/teres far/fares mor/mores val/vais val/vales gol/góis haver/haveres \
                     ser/seres cão/caos cão/cãos";
        for pair in pairs.split_whitespace() {
            let (word, other) = pair.split_once('/').expect("a pair");
            let forms = other_numbers(word);
            assert!(!forms.contains(&fold(other)), "{pair}: {forms:?}");
        }
    }

    #[test]
    fn a_word_that_ends_in_l_has_the_spanish_plural_too() {
        // SPEC-0010-R79.
        assert!(other_numbers("animal").contains(&"animales".to_string()));
        assert!(other_numbers("Papel").contains(&"papeles".to_string()));
    }

    #[test]
    fn only_words_of_latin_letters_have_another_number() {
        // SPEC-0010-R79: short words, function words, numbers, mixtures, and
        // letters of other languages give nothing.
        for word in [
            "",
            "a",
            "pe",
            "de",
            "como",
            "2024",
            "a4b",
            "e-mail",
            "中国合同",
            "договор",
            "straße",
            "brød",
            "são",
            "sem",
            "tem",
        ] {
            assert!(other_numbers(word).is_empty(), "{word}");
        }
    }

    #[test]
    fn a_form_is_folded_new_and_given_once() {
        for (one, many) in PAIRS {
            for word in [one, many] {
                let forms = other_numbers(word);
                for (index, form) in forms.iter().enumerate() {
                    assert_eq!(&fold(form), form, "{word}");
                    assert_ne!(*form, fold(word), "{word}");
                    assert!(!forms[..index].contains(form), "{word}: {form}");
                }
            }
        }
    }
}
