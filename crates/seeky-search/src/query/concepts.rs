//! The reading of a query: one list of concepts (ADR-0109, SPEC-0010 §5.2,
//! R78 to R83).
//!
//! Every reader of the words of a query takes this list. The reading is total:
//! any text gives a list.

use super::boolean::folded_tokens;
use super::classify::{self, trim_punctuation, trim_token};
use super::normalize::{fold, is_combining_mark, nfc};
use seeky_core::function_words::is_function_word;
use seeky_core::{
    BooleanExpr, Concept, ConceptKind, MAX_CONCEPTS, QueryRule, WordStart, other_numbers, pieces,
};
use std::collections::HashSet;

/// What the words of a query are.
pub(crate) struct Reading {
    /// The words with their forms, in the order of the query (R78).
    pub concepts: Vec<Concept>,
    /// The function words that are no concept, folded, each once (R81).
    pub function_words: Vec<String>,
    /// The different words of the person: the parts of the query that gave a
    /// concept which is no function word (R19). The pieces of one word count
    /// once.
    pub content_terms: usize,
}

/// One occurrence of a word, before the occurrences of one word become one
/// concept.
struct Occurrence {
    concept: Concept,
    /// The forms that make another occurrence the same word. A joined spelling
    /// that two pieces share is not among them.
    own: Vec<String>,
    /// A word of the strict predicate: it gets no other form.
    strict: bool,
    /// A function word, which is a concept only when the query has nothing else.
    function: bool,
    /// The word that this comes from: a chain, a code, or a strict word.
    source: usize,
    /// Whether it counts as a content term.
    content: bool,
}

/// Read the words of `text`, the query without filters, operators, and excluded
/// terms. `predicate` is the strict part of the query; `typing` says that the
/// person may still be typing the last word.
pub(crate) fn read(
    text: &str,
    predicate: Option<&BooleanExpr>,
    extensions: &[String],
    typing: bool,
) -> Reading {
    let text = nfc(text);
    let mut strict_terms = HashSet::new();
    if let Some(predicate) = predicate {
        collect_terms(predicate, &mut strict_terms);
    }
    let mut reader = Reader {
        extensions,
        strict_terms,
        shouted: is_shouted(&text),
        source: 0,
        found: Vec::new(),
    };
    for word in text.split_whitespace() {
        reader.word(word);
    }
    let mut found = reader.found;
    // A single character, a number, and a function word have `Never`.
    if typing
        && let Some(last) = found.last_mut()
        && !last.strict
        && (last.concept.start == WordStart::WhenAlone || last.concept.kind.is_code())
    {
        last.concept.start = WordStart::Typing;
    }
    gather(found)
}

/// Make one concept of the occurrences of one word, and set the function words
/// aside (R78, R81).
fn gather(found: Vec<Occurrence>) -> Reading {
    let only_function_words = found.iter().all(|occurrence| occurrence.function);
    let mut kept: Vec<Occurrence> = Vec::new();
    let mut function_words = Vec::new();
    let mut content_terms = 0;
    let mut counted = None;
    for occurrence in found {
        if occurrence.function && !only_function_words {
            for form in occurrence.concept.forms.into_iter().take(1) {
                push_new(&mut function_words, form);
            }
            continue;
        }
        let same = kept
            .iter_mut()
            .find(|known| known.own.iter().any(|form| occurrence.own.contains(form)));
        if let Some(known) = same {
            if !known.strict {
                for form in occurrence.concept.forms {
                    push_new(&mut known.concept.forms, form);
                }
                for form in occurrence.own {
                    push_new(&mut known.own, form);
                }
                if occurrence.concept.start == WordStart::Typing {
                    known.concept.start = WordStart::Typing;
                }
            }
        } else if kept.len() < MAX_CONCEPTS {
            if occurrence.content && counted != Some(occurrence.source) {
                content_terms += 1;
                counted = Some(occurrence.source);
            }
            kept.push(occurrence);
        }
    }
    Reading {
        concepts: kept.into_iter().map(|known| known.concept).collect(),
        function_words,
        content_terms,
    }
}

/// The terms that a strict predicate asks for.
fn collect_terms<'a>(expr: &'a BooleanExpr, terms: &mut HashSet<&'a str>) {
    match expr {
        BooleanExpr::Term { term } => {
            terms.insert(term);
        }
        BooleanExpr::Phrase { terms: phrase } => terms.extend(phrase.iter().map(String::as_str)),
        BooleanExpr::And { children } | BooleanExpr::Or { children } => {
            for child in children {
                collect_terms(child, terms);
            }
        }
        BooleanExpr::Not { .. } => {}
    }
}

/// A run of letters and digits of a word, by its bytes.
#[derive(Clone, Copy)]
struct Run {
    start: usize,
    end: usize,
}

struct Reader<'a> {
    extensions: &'a [String],
    strict_terms: HashSet<&'a str>,
    /// The whole query is in capitals, so capitals say nothing about a word.
    shouted: bool,
    /// The number of the word that is being read.
    source: usize,
    found: Vec<Occurrence>,
}

impl Reader<'_> {
    /// Read one word that stands between white space.
    fn word(&mut self, word: &str) {
        // A code and a strict word are kept as typed, without the punctuation
        // around them. The other words are cut at every sign anyway.
        let typed = trim_punctuation(word);
        let tokens = folded_tokens(typed);
        if tokens.is_empty() {
            return;
        }
        self.source += 1;
        let kind = match classify::identifier_rule(typed, self.extensions) {
            Some(QueryRule::IdentifierPath) => ConceptKind::Path,
            Some(_) => ConceptKind::Code,
            None => ConceptKind::Word,
        };
        if !self.strict_terms.is_empty()
            && tokens
                .iter()
                .all(|token| self.strict_terms.contains(token.as_str()))
        {
            let itself = folded(&tokens.join(" "));
            let content = !is_function_word(&itself);
            let mut found = occurrence(typed, vec![itself], kind, WordStart::Never);
            found.strict = true;
            found.content = content;
            self.push(found);
        } else if kind.is_code() {
            let forms = code_forms(typed);
            self.push(occurrence(typed, forms, kind, WordStart::Never));
        } else {
            self.chains(trim_token(word));
        }
    }

    /// Cut a word into runs of letters and digits, and group the runs that one
    /// `-`, `_`, or `.` joins (R80).
    fn chains(&mut self, typed: &str) {
        // `1°` is `1º`. Both signs are two bytes long, so a place in the one
        // text is the same place in the other.
        let mut word = String::with_capacity(typed.len());
        for mut character in typed.chars() {
            if character == '°' && word.ends_with(char::is_numeric) {
                character = 'º';
            }
            word.push(character);
        }
        let mut chain: Vec<Run> = Vec::new();
        let mut start = None;
        for (at, character) in word.char_indices().chain([(word.len(), ' ')]) {
            let mark = is_combining_mark(character);
            if (character.is_alphanumeric() && !mark) || (mark && start.is_some()) {
                start.get_or_insert(at);
            } else if let Some(start) = start.take() {
                if let Some(previous) = chain.last()
                    && !matches!(&word[previous.end..start], "-" | "_" | ".")
                {
                    self.chain(typed, &word, &chain);
                    self.source += 1;
                    chain.clear();
                }
                chain.push(Run { start, end: at });
            }
        }
        self.chain(typed, &word, &chain);
    }

    /// Read the runs of one chain.
    fn chain(&mut self, typed: &str, word: &str, runs: &[Run]) {
        let (Some(first), Some(last)) = (runs.first(), runs.last()) else {
            return;
        };
        let is_date = |three: &[Run]| classify::is_iso_date(&word[three[0].start..three[2].end]);
        let pieces: Vec<&str> = runs
            .iter()
            .flat_map(|run| pieces(&word[run.start..run.end]))
            .collect();
        let singles = pieces.iter().filter(|piece| is_single(piece)).count();
        if pieces.len() >= 2
            && (singles == pieces.len() || (pieces.len() == 2 && singles == 1))
            && !runs.windows(3).any(is_date)
        {
            self.whole(&typed[first.start..last.end], &pieces);
            return;
        }
        let joined = (runs.len() > 1
            && runs
                .iter()
                .any(|run| word[run.start..run.end].chars().any(is_letter)))
        .then(|| {
            runs.iter()
                .map(|run| folded(&word[run.start..run.end]))
                .collect::<String>()
        });
        let mut at = 0;
        while at < runs.len() {
            if let Some(three) = runs.get(at..at + 3)
                && is_date(three)
            {
                self.date(&typed[three[0].start..three[2].end]);
                at += 3;
            } else {
                self.run(word, runs[at], joined.as_deref());
                at += 1;
            }
        }
    }

    /// A word of two pieces of which one is a single character, or of single
    /// characters only, stays one concept (R80).
    fn whole(&mut self, typed: &str, pieces: &[&str]) {
        let lower: Vec<String> = pieces.iter().map(|piece| folded(piece)).collect();
        let has_letter = lower.iter().any(|piece| piece.chars().any(is_letter));
        let mut forms = Vec::new();
        if has_letter {
            forms.push(lower.concat());
        }
        forms.push(lower.join(" "));
        let last = pieces.last().copied().unwrap_or_default();
        if last.chars().all(is_letter)
            && let Some((_, before)) = lower.split_last()
        {
            for number in other_numbers(last) {
                push_new(&mut forms, format!("{}{number}", before.concat()));
                push_new(&mut forms, format!("{} {number}", before.join(" ")));
            }
        }
        let start = if has_letter {
            WordStart::WhenAlone
        } else {
            WordStart::Never
        };
        self.push(occurrence(typed, forms, ConceptKind::Word, start));
    }

    fn push(&mut self, mut found: Occurrence) {
        found.source = self.source;
        self.found.push(found);
    }

    /// An ISO date: its three numbers in a row, and joined.
    fn date(&mut self, typed: &str) {
        let forms = vec![typed.replace('-', " "), typed.replace('-', "")];
        self.push(occurrence(
            typed,
            forms,
            ConceptKind::Word,
            WordStart::Never,
        ));
    }

    /// The pieces of one run, each a word of its own (R80, R81).
    fn run(&mut self, word: &str, run: Run, joined: Option<&str>) {
        let text = &word[run.start..run.end];
        let beside_apostrophe =
            word[..run.start].ends_with(['\'', '’']) || word[run.end..].starts_with(['\'', '’']);
        let pieces: Vec<&str> = pieces(text).collect();
        let whole_run = (pieces.len() > 1).then(|| folded(text));
        for piece in pieces {
            let itself = folded(piece);
            if itself.is_empty() {
                continue;
            }
            let listed = is_function_word(&itself);
            // `OS 1234` and `anexo E` name something. A single capital at the
            // start of a query is how a sentence begins.
            let named = listed
                && !self.shouted
                && piece
                    .chars()
                    .filter(|c| is_letter(*c))
                    .all(char::is_uppercase)
                && !(is_single(piece) && self.found.is_empty());
            let function = listed && !named;
            if !function && beside_apostrophe && is_single(piece) && piece.chars().all(is_letter) {
                continue;
            }
            let start = if listed
                || is_single(piece)
                || !itself.chars().any(is_letter)
                || other_ordinal(&itself).is_some()
            {
                WordStart::Never
            } else {
                WordStart::WhenAlone
            };
            let mut own = vec![itself.clone()];
            own.extend(other_ordinal(&itself));
            for number in other_numbers(piece) {
                push_new(&mut own, number);
            }
            let mut found = occurrence(piece, own, ConceptKind::Word, start);
            for form in whole_run.iter().map(String::as_str).chain(joined) {
                push_new(&mut found.concept.forms, form.to_string());
            }
            found.function = function;
            found.content = !function;
            self.push(found);
        }
    }
}

/// An occurrence whose forms are all its own.
fn occurrence(typed: &str, forms: Vec<String>, kind: ConceptKind, start: WordStart) -> Occurrence {
    Occurrence {
        own: forms.clone(),
        concept: Concept {
            word: typed.to_string(),
            forms,
            kind,
            start,
        },
        strict: false,
        function: false,
        source: 0,
        content: true,
    }
}

/// The forms of a code (R83): cut as the index cuts it, joined, and cut also
/// between letters and digits.
fn code_forms(typed: &str) -> Vec<String> {
    let lower = folded(typed);
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect();
    let mut forms = vec![tokens.join(" ")];
    if typed
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
    {
        push_new(&mut forms, tokens.concat());
    }
    let cut: Vec<&str> = tokens.iter().flat_map(|token| pieces(token)).collect();
    push_new(&mut forms, cut.join(" "));
    forms
}

/// The other spelling of a folded ordinal: `1º` and `1o`, `1ª` and `1a`.
fn other_ordinal(piece: &str) -> Option<String> {
    let mut digits = piece.chars();
    let other = match digits.next_back()? {
        'º' => 'o',
        'o' => 'º',
        'ª' => 'a',
        'a' => 'ª',
        _ => return None,
    };
    let digits = digits.as_str();
    (!digits.is_empty() && digits.chars().all(char::is_numeric)).then(|| format!("{digits}{other}"))
}

/// A form is its own fold. Folding leaves a mark behind for a few letters
/// (`İ`), so the marks are removed once more.
fn folded(text: &str) -> String {
    let mut folded = fold(text);
    folded.retain(|character| !is_combining_mark(character));
    folded
}

/// A letter of a word; the ordinal signs belong to numbers.
fn is_letter(character: char) -> bool {
    character.is_alphabetic() && !matches!(character, 'º' | 'ª')
}

fn is_single(piece: &str) -> bool {
    piece.chars().filter(|c| !is_combining_mark(*c)).count() == 1
}

/// Every letter is a capital, and a word is too long to be an acronym.
fn is_shouted(text: &str) -> bool {
    text.chars()
        .filter(|c| is_letter(*c))
        .all(char::is_uppercase)
        && text
            .split(|c| !is_letter(c))
            .any(|word| word.chars().count() > 4)
}

fn push_new(forms: &mut Vec<String>, form: String) {
    if !forms.contains(&form) {
        forms.push(form);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{QueryEnvironment, analyze_typing};
    use seeky_core::{QueryAnalysis, QueryConfig};

    fn analysis(query: &str, typing: bool) -> QueryAnalysis {
        let extensions: Vec<String> = ["pdf", "docx", "txt"].map(String::from).to_vec();
        let environment = QueryEnvironment {
            extensions: &extensions,
            ..QueryEnvironment::default()
        };
        analyze_typing(query, &QueryConfig::default(), &environment, typing)
    }

    fn concepts(query: &str) -> Vec<Concept> {
        analysis(query, false).concepts
    }

    fn words(query: &str) -> Vec<String> {
        concepts(query).into_iter().map(|c| c.word).collect()
    }

    fn forms(query: &str) -> Vec<Vec<String>> {
        concepts(query).into_iter().map(|c| c.forms).collect()
    }

    fn list<const N: usize>(forms: [&[&str]; N]) -> Vec<Vec<String>> {
        forms
            .iter()
            .map(|one| one.iter().map(|form| (*form).to_string()).collect())
            .collect()
    }

    #[test]
    fn a_word_and_its_plural_are_one_concept() {
        // SPEC-0010-R78.
        assert_eq!(
            forms("contrato Contratos CONTRATO"),
            list([&["contrato", "contratos"]])
        );
        assert_eq!(words("reuniões reunião"), ["reuniões"]);
        assert_eq!(words("animal animais"), ["animal"]);
        // Other words stay other concepts, in the order of the query.
        assert_eq!(words("sala contrato salas"), ["sala", "contrato"]);
        assert_eq!(words("contrato contratado"), ["contrato", "contratado"]);
    }

    #[test]
    fn pieces_of_one_word_stay_apart() {
        // SPEC-0010-R78: a joined spelling that two pieces share.
        assert_eq!(words("covid-19"), ["covid", "19"]);
        assert_eq!(words("NotaFiscal123"), ["Nota", "Fiscal", "123"]);
        assert_eq!(words("docs/plans"), ["docs", "plans"]);
    }

    #[test]
    fn glued_names_split_at_case_and_digits() {
        // SPEC-0010-R80.
        assert_eq!(
            forms("NotaFiscal123"),
            list([
                &["nota", "notas", "notafiscal123"],
                &["fiscal", "fiscais", "fiscals", "fiscales", "notafiscal123"],
                &["123", "notafiscal123"],
            ])
        );
        // One single character keeps a word of two pieces whole.
        assert_eq!(forms("iPhone")[0][..2], ["iphone", "i phone"]);
        assert_eq!(
            forms("relatorio2024")[1],
            vec!["2024".to_string(), "relatorio2024".to_string()]
        );
        // A glued name has the joined word of its chain too.
        assert!(forms("nota_fiscal")[0].contains(&"notafiscal".to_string()));
    }

    #[test]
    fn joined_and_separate_spellings_are_one_word() {
        // SPEC-0010-R80.
        let covid = list([&["covid", "covids", "covid19"], &["19", "covid19"]]);
        for query in ["covid-19", "covid19", "Covid_19", "covid.19"] {
            assert_eq!(forms(query), covid, "{query}");
        }
        assert_eq!(forms("covid 19"), list([&["covid", "covids"], &["19"]]));
    }

    #[test]
    fn two_pieces_with_a_single_character_stay_whole() {
        // SPEC-0010-R80.
        for (query, expected) in [
            ("utf-8", &["utf8", "utf 8"][..]),
            ("a4", &["a4", "a 4"]),
            ("mp3", &["mp3", "mp 3"]),
            ("r2d2", &["r2d2", "r 2 d 2"]),
            ("python3", &["python3", "python 3"]),
            // Function words are looked for only after this rule.
            ("o.a", &["oa", "o a"]),
        ] {
            assert_eq!(forms(query), list([expected]), "{query}");
        }
        // The other number of the last piece, when it has three letters.
        let mail = forms("e-mail");
        assert_eq!(mail.len(), 1);
        assert_eq!(mail[0][..2], ["email", "e mail"]);
        assert!(mail[0].contains(&"emails".to_string()));
        assert!(mail[0].contains(&"e mails".to_string()));
        assert_eq!(words("e-mail email"), ["e-mail"]);
    }

    #[test]
    fn a_single_character_that_stands_alone_counts() {
        // SPEC-0010-R80.
        assert_eq!(words("vitamina c"), ["vitamina", "c"]);
        assert_eq!(words("aula 5"), ["aula", "5"]);
        for concept in concepts("vitamina c") {
            assert_eq!(concept.start == WordStart::Never, concept.word == "c");
        }
        // A function word, and a letter beside an apostrophe, do not.
        assert_eq!(words("casa e jardim"), ["casa", "jardim"]);
        assert_eq!(words("copo d'água"), ["copo", "água"]);
        assert_eq!(words("it’s raining"), ["raining"]);
    }

    #[test]
    fn an_ordinal_has_both_spellings() {
        // SPEC-0010-R80.
        for (query, expected) in [
            ("1º", &["1º", "1o"][..]),
            ("1°", &["1º", "1o"]),
            ("1o", &["1o", "1º"]),
            ("2ª", &["2ª", "2a"]),
            ("10a", &["10a", "10ª"]),
        ] {
            assert_eq!(forms(query), list([expected]), "{query}");
            assert_eq!(concepts(query)[0].start, WordStart::Never, "{query}");
        }
        assert_eq!(words("2ªfeira"), ["2ª", "feira"]);
        assert_eq!(words("1º 1o"), ["1º"]);
        // `10A` and `3am` are a number and letters, not ordinals.
        assert_eq!(forms("10A"), list([&["10a", "10 a"]]));
        assert_eq!(forms("3am"), list([&["3am", "3 am"]]));
    }

    #[test]
    fn an_iso_date_is_one_concept() {
        // SPEC-0010-R80.
        let date: &[&str] = &["2024 03 15", "20240315"];
        assert_eq!(forms("2024-03-15"), list([date]));
        assert_eq!(forms("ata.2024-03-15")[1], list([date])[0]);
        assert_eq!(concepts("2024-03-15")[0].start, WordStart::Never);
    }

    #[test]
    fn function_words_are_never_a_concept() {
        // SPEC-0010-R81.
        let analysis = analysis("Como fazer a declaração de imposto de renda", false);
        let words: Vec<&str> = analysis.concepts.iter().map(|c| c.word.as_str()).collect();
        assert_eq!(words, ["fazer", "declaração", "imposto", "renda"]);
        assert_eq!(analysis.function_words, ["como", "a", "de"]);
    }

    #[test]
    fn a_query_of_function_words_only_keeps_them() {
        // SPEC-0010-R81, R82.
        let analysis = analysis("to be or not to be", true);
        assert_eq!(analysis.function_words, Vec::<String>::new());
        let words: Vec<&str> = analysis.concepts.iter().map(|c| c.word.as_str()).collect();
        assert_eq!(words, ["to", "be", "or", "not"]);
        assert!(
            analysis
                .concepts
                .iter()
                .all(|c| c.start == WordStart::Never)
        );
    }

    #[test]
    fn an_acronym_in_capitals_is_a_word() {
        // SPEC-0010-R81.
        for (query, expected) in [
            ("OS 1234", &["OS", "1234"][..]),
            ("DAS 2025", &["DAS", "2025"]),
            ("IT budget", &["IT", "budget"]),
            ("Vitamina A", &["Vitamina", "A"]),
            ("anexo E", &["anexo", "E"]),
            // The first word of a query is how a sentence begins.
            ("O relatório", &["relatório"]),
            ("E se chover", &["chover"]),
        ] {
            assert_eq!(words(query), expected, "{query}");
        }
        assert!(
            concepts("OS 1234")
                .iter()
                .all(|c| c.start == WordStart::Never)
        );
    }

    #[test]
    fn capitals_of_a_whole_sentence_do_not_count() {
        // SPEC-0010-R81.
        assert_eq!(
            words("NOTA DE ENTRADA DA EMPRESA"),
            ["NOTA", "ENTRADA", "EMPRESA"]
        );
        assert_eq!(words("VITAMINA A"), ["VITAMINA"]);
        // No word of more than four letters: these capitals name things.
        assert_eq!(words("NF DA OS"), ["NF", "DA", "OS"]);
    }

    #[test]
    fn the_forms_of_a_code_are_its_spellings() {
        // SPEC-0010-R83.
        for (query, expected) in [
            ("XT-6578", &["xt 6578", "xt6578"][..]),
            ("XT6578", &["xt6578", "xt 6578"]),
            (
                "550e8400-e29b-41d4-a716-446655440000",
                &[
                    "550e8400 e29b 41d4 a716 446655440000",
                    "550e8400e29b41d4a716446655440000",
                    "550 e 8400 e 29 b 41 d 4 a 716 446655440000",
                ],
            ),
            ("v2.0.1", &["v2 0 1", "v 2 0 1"]),
            ("joão2@x.com", &["joao2 x com", "joao 2 x com"]),
            ("Reports/2024/annual.pdf", &["reports 2024 annual pdf"]),
            ("notafiscal123", &["notafiscal123", "notafiscal 123"]),
        ] {
            let concepts = concepts(query);
            assert_eq!(concepts.len(), 1, "{query}");
            assert_eq!(concepts[0].forms, list([expected])[0], "{query}");
            let kind = if query.contains('/') {
                ConceptKind::Path
            } else {
                ConceptKind::Code
            };
            assert_eq!(concepts[0].kind, kind, "{query}");
            assert_eq!(concepts[0].start, WordStart::Never, "{query}");
            assert_eq!(concepts[0].word, query);
        }
        assert_eq!(words("XT-6578 xt6578"), ["XT-6578"]);
        // The punctuation around a code is not part of it.
        assert_eq!(
            words("(XT-6578), v2.0.1? “abc123”."),
            ["XT-6578", "v2.0.1", "abc123"]
        );
        assert!(concepts("(XT-6578),")[0].kind.is_code());
    }

    #[test]
    fn words_of_a_strict_query_have_no_other_form() {
        // SPEC-0010-R78, R79, R82.
        assert_eq!(
            forms("\"contratos de NotaFiscal123\""),
            list([&["contratos"], &["de"], &["notafiscal123"]])
        );
        assert_eq!(forms("+e-mail"), list([&["e mail"]]));
        let analysis = analysis("casas +contratos -aluguel", true);
        let starts: Vec<WordStart> = analysis.concepts.iter().map(|c| c.start).collect();
        assert_eq!(starts, [WordStart::WhenAlone, WordStart::Never]);
        assert_eq!(analysis.concepts[0].forms, ["casas", "casa"]);
        assert_eq!(analysis.concepts[1].forms, ["contratos"]);
        // The function words of a quote are words of the quote.
        assert_eq!(
            forms("\"nota de entrega\""),
            list([&["nota"], &["de"], &["entrega"]])
        );
        // The word of the quote stays exact when it is typed again outside.
        assert_eq!(forms("\"contrato\" contratos"), list([&["contrato"]]));
    }

    #[test]
    fn only_the_word_being_typed_is_searched_by_its_start() {
        // SPEC-0010-R82.
        let starts = |query: &str, typing: bool| -> Vec<WordStart> {
            analysis(query, typing)
                .concepts
                .iter()
                .map(|c| c.start)
                .collect()
        };
        use WordStart::{Never, Typing, WhenAlone};
        assert_eq!(starts("nota fisc", false), [WhenAlone, WhenAlone]);
        assert_eq!(starts("nota fisc", true), [WhenAlone, Typing]);
        // Only the last piece of the last word.
        assert_eq!(starts("NotaFisc", true), [WhenAlone, Typing]);
        assert_eq!(starts("NotaFiscal123", true), [WhenAlone, WhenAlone, Never]);
        // A single character, a number, a date, and a function word never.
        assert_eq!(starts("nota f", true), [WhenAlone, Never]);
        assert_eq!(starts("nota 2024", true), [WhenAlone, Never]);
        assert_eq!(starts("nota 2024-03-15", true), [WhenAlone, Never]);
        assert_eq!(starts("nota de", true), [WhenAlone]);
        // A code only while it is typed.
        assert_eq!(starts("XT-65781", true), [Typing]);
        assert_eq!(starts("XT-65781", false), [Never]);
        // Typed again: the concept that is there is the one being typed.
        assert_eq!(starts("sala casa sala", true), [Typing, WhenAlone]);
    }

    #[test]
    fn a_query_in_chinese_is_one_word() {
        let concepts = concepts("中国合同");
        assert_eq!(concepts.len(), 1);
        assert_eq!(concepts[0].forms, ["中国合同"]);
        assert_eq!(concepts[0].start, WordStart::WhenAlone);
    }

    #[test]
    fn a_pasted_page_gives_at_most_64_concepts() {
        // SPEC-0010-R78.
        let page: String = (1000..1500).map(|number| format!("{number} ")).collect();
        let concepts = concepts(&page);
        assert_eq!(concepts.len(), MAX_CONCEPTS);
        assert_eq!(concepts[0].word, "1000");
        assert_eq!(concepts[MAX_CONCEPTS - 1].word, "1063");
    }

    #[test]
    fn reading_never_panics_and_forms_are_folded() {
        // SPEC-0010-R21, R78: a seeded sweep over any character, with the signs
        // that the rules read coming more often.
        const SIGNS: &[char] = &[
            'a', 'o', 'A', 'B', 'e', 's', 'x', '1', '2', '0', '4', ' ', ' ', '-', '_', '.', '/',
            '\\', '\'', '’', '"', '+', '(', ')', '@', ':', 'º', 'ª', '°', 'İ', 'ß', '\u{301}',
            '\u{345}', 'ǅ', '中', ',', '?', '!', ':', ';', '[', ']', '“', '”',
        ];
        let mut seed = 0x5eed_u64;
        let mut next = move |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % below
        };
        for round in 0..6_000_u32 {
            let length = next(40);
            let text: String = (0..length)
                .filter_map(|_| {
                    if next(4) == 0 {
                        char::from_u32(u32::try_from(next(0x11_0000)).ok()?)
                    } else {
                        SIGNS
                            .get(usize::try_from(next(SIGNS.len() as u64)).ok()?)
                            .copied()
                    }
                })
                .collect();
            let analysis = analysis(&text, round % 2 == 0);
            assert!(analysis.concepts.len() <= MAX_CONCEPTS);
            for concept in &analysis.concepts {
                assert!(!concept.forms.is_empty(), "{text:?}");
                // The punctuation around a word is not part of it.
                let punctuation = |c: char| ",;:!?()[]{}<>\"'“”".contains(c);
                assert!(
                    !concept.word.starts_with(punctuation) && !concept.word.ends_with(punctuation),
                    "{text:?} {:?}",
                    concept.word
                );
                for (index, form) in concept.forms.iter().enumerate() {
                    assert!(!form.is_empty(), "{text:?}");
                    assert_eq!(&fold(form), form, "{text:?}");
                    assert!(
                        form.split(' ').all(|token| !token.is_empty()
                            && token
                                .chars()
                                .all(|c| c.is_alphanumeric() || is_combining_mark(c))),
                        "{text:?} {form:?}"
                    );
                    assert!(!concept.forms[..index].contains(form), "{text:?}");
                }
            }
            for word in &analysis.function_words {
                assert!(is_function_word(word), "{text:?}");
            }
        }
    }

    #[test]
    fn the_first_form_is_the_word_itself() {
        // SPEC-0010-R78.
        for query in ["Renovação", "contratos", "AÇÕES", "中国合同", "2024"] {
            assert_eq!(concepts(query)[0].forms[0], fold(query), "{query}");
        }
    }
}
