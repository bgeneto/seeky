//! The maker of questions of `desk-check` and of `sdc-desk-v1`
//! (SPEC-0003-R46, SPEC-0004-R30 and R31). All sources are synthetic.

#![allow(clippy::unwrap_used)]

use seeky_bench::Result;
use seeky_bench::desk_questions::{
    DeskFile, DeskQuestion, DeskSource, FileKind, RULE_KINDS, count_per_kind, make_questions,
    proportions, query_words,
};
use seeky_bench::perf::resources::{ProcessRss, RssMonitor, RssSampler};
use seeky_eval::{AnswerUnit, QueryKind};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SEED: &str = "desk-test";

#[derive(Clone)]
struct File {
    number: u32,
    family: u64,
    stem: String,
    extension: String,
    folders: Vec<String>,
    recognized: bool,
    language: Option<String>,
    passages: Vec<String>,
}

impl File {
    fn family(mut self, family: u64) -> Self {
        self.family = family;
        self
    }

    fn recognized(mut self) -> Self {
        self.recognized = true;
        self
    }

    fn folders(mut self, folders: &[&str]) -> Self {
        self.folders = folders.iter().map(ToString::to_string).collect();
        self
    }
}

fn file(number: u32, name: &str, language: &str, passages: &[&str]) -> File {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    File {
        number,
        family: u64::from(number),
        stem: stem.to_string(),
        extension: extension.to_string(),
        // One letter: no folder question, unless a test names folders.
        folders: vec!["R".to_string()],
        recognized: false,
        language: (!language.is_empty()).then(|| language.to_string()),
        passages: passages.iter().map(ToString::to_string).collect(),
    }
}

/// A file that makes each word known to a second family, and puts no two of
/// them in one place.
fn vocabulary(number: u32, language: &str, words: &str) -> File {
    let words: Vec<&str> = words.split_whitespace().collect();
    file(number, "zz.txt", language, &words)
}

struct Source(Vec<File>);

impl DeskSource for Source {
    fn visit(&self, each: &mut dyn FnMut(&DeskFile<'_>)) -> Result<()> {
        for file in &self.0 {
            let folders: Vec<&str> = file.folders.iter().map(String::as_str).collect();
            let passages: Vec<&str> = file.passages.iter().map(String::as_str).collect();
            each(&DeskFile {
                number: file.number,
                family: file.family,
                kind: FileKind::of_extension(&file.extension),
                stem: &file.stem,
                extension: &file.extension,
                folders: &folders,
                recognized: file.recognized,
                language: file.language.as_deref(),
                bytes: passages.iter().map(|p| p.len() as u64).sum(),
                passages: &passages,
            });
        }
        Ok(())
    }
}

fn questions(files: Vec<File>) -> Vec<DeskQuestion> {
    make_questions(&Source(files), 100, SEED).unwrap()
}

/// The questions of a kind whose target is this file.
fn of(questions: &[DeskQuestion], kind: QueryKind, number: u32) -> Vec<&DeskQuestion> {
    questions
        .iter()
        .filter(|q| q.kind == kind && q.targets.contains(&number))
        .collect()
}

fn one(questions: &[DeskQuestion], kind: QueryKind, number: u32) -> &DeskQuestion {
    let found = of(questions, kind, number);
    assert_eq!(found.len(), 1, "{kind:?} of file {number}");
    found[0]
}

fn words_of(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

/// Whether the words stand in `text` in the order of the question.
fn in_order(text: &str, question: &str) -> bool {
    let text = fold(text);
    let mut rest = text.split(|c: char| !c.is_alphanumeric());
    words_of(&fold(question))
        .iter()
        .all(|word| rest.any(|seen| seen == *word))
}

#[test]
fn a_name_question_has_words_of_the_name_and_every_file_with_that_name() {
    let files = vec![
        file(1, "relatorioFinal obra.pdf", "pt", &["texto"]),
        file(2, "RelatorioFinal Obra.docx", "pt", &["outro"]),
        file(3, "orçamento piscina.pdf", "pt", &["texto"]),
    ];
    let made = questions(files);
    let asked: Vec<_> = of(&made, QueryKind::Name, 1);
    assert!(!asked.is_empty());
    for question in asked {
        assert_eq!(question.targets, [1, 2]);
        assert_eq!(question.answer, AnswerUnit::Family);
        assert_eq!(question.evidence, None);
        // `relatorioFinal` is split.
        for word in words_of(&question.text) {
            assert!(["relatorio", "final", "obra"].contains(&word));
        }
    }
    let other = one(&made, QueryKind::Name, 3);
    assert!(in_order("orçamento piscina", &other.text));
}

#[test]
fn a_name_that_many_families_have_is_not_asked() {
    let named = |count: u32| -> Vec<File> {
        (1..=count)
            .map(|number| file(number, "leitura campo.pdf", "pt", &["texto"]))
            .collect()
    };
    let made = questions(named(10));
    assert_eq!(one(&made, QueryKind::Name, 1).targets.len(), 10);
    assert_eq!(count_per_kind(&questions(named(11)))[&QueryKind::Name], 0);
}

#[test]
fn a_file_without_text_is_asked_by_the_words_of_its_name() {
    let files = vec![
        file(1, "foto cachoeira serra verão grande 2021.jpg", "", &[]),
        file(2, "cachoeira.txt", "pt", &["texto"]),
    ];
    let made = questions(files);
    let question = one(&made, QueryKind::NoText, 1);
    assert!(query_words(&question.text) <= 4);
    assert!(in_order(
        "foto cachoeira serra verão grande 2021",
        &question.text
    ));
    assert!(of(&made, QueryKind::NoText, 2).is_empty());
    assert!(of(&made, QueryKind::Name, 1).is_empty());
}

const TITLE: &str = "Regulamento Municipal de Arborização Urbana";

fn title_vocabulary() -> File {
    vocabulary(90, "pt", "regulamento municipal arborização urbana")
}

#[test]
fn a_title_question_has_words_of_the_title() {
    let body = format!("\n{TITLE}\n\nTexto.");
    let made = questions(vec![file(1, "doc.pdf", "pt", &[&body]), title_vocabulary()]);
    let question = one(&made, QueryKind::Title, 1);
    assert!((2..=4).contains(&query_words(&question.text)));
    assert!(in_order(TITLE, &question.text));
    assert_eq!(question.text, question.text.to_lowercase());
    assert_eq!(question.evidence, Some((1, 0)));
}

// A letterhead is the first line of many files. The title is the next line.
#[test]
fn a_line_that_two_families_have_is_no_title() {
    let head = "Prefeitura Municipal Secretaria";
    let body = format!("{head}\n{TITLE}");
    let made = questions(vec![
        file(1, "a.pdf", "pt", &[&body]),
        file(2, "b.pdf", "pt", &[head]),
        title_vocabulary(),
        vocabulary(98, "pt", "prefeitura municipal secretaria"),
    ]);
    let question = one(&made, QueryKind::Title, 1);
    assert!(in_order(TITLE, &question.text));
}

fn detail_files(name: &str, first: &str) -> Vec<File> {
    vec![
        file(
            1,
            name,
            "pt",
            &[first, "A bomba hidráulica sofreu vazamento.", "Fim."],
        ),
        vocabulary(91, "pt", "bomba hidráulica sofreu vazamento"),
    ]
}

#[test]
fn a_name_and_detail_question_adds_words_from_the_middle() {
    let made = questions(detail_files("parecer trator.pdf", "Capa."));
    let question = one(&made, QueryKind::NameAndDetail, 1);
    let words = words_of(&question.text);
    // The two longest words of the middle passage, after one or two of the name.
    assert!(words.ends_with(&["hidráulica", "vazamento"]));
    assert!((3..=4).contains(&words.len()));
    assert!(
        words[..words.len() - 2]
            .iter()
            .all(|word| ["parecer", "trator"].contains(word))
    );
    assert_eq!(question.evidence, Some((1, 1)));
}

#[test]
fn a_title_and_detail_question_adds_words_from_the_middle() {
    let mut files = detail_files("d.pdf", TITLE);
    files.push(title_vocabulary());
    let made = questions(files);
    let question = one(&made, QueryKind::TitleAndDetail, 1);
    let words = words_of(&question.text);
    assert!(words.ends_with(&["hidráulica", "vazamento"]));
    assert!(in_order(TITLE, &words[..words.len() - 2].join(" ")));
}

#[test]
fn a_folder_question_names_a_folder_and_the_file() {
    let folders = ["Acervo", "Licitações"];
    let made = questions(vec![
        file(1, "planilha custos.xlsx", "pt", &["valores"]).folders(&folders),
        file(2, "edital.pdf", "pt", &["regras"]).folders(&folders),
    ]);
    let question = one(&made, QueryKind::Folder, 1);
    assert_eq!(question.answer, AnswerUnit::File);
    assert_eq!(question.targets, [1]);
    let words = words_of(&question.text);
    assert!(["acervo", "licitações"].contains(&words[0]));
    assert!(
        words[1..]
            .iter()
            .all(|word| ["planilha", "custos"].contains(word))
    );
}

#[test]
fn a_copies_question_has_a_word_of_one_copy_only() {
    let text = ["Ata."];
    let made = questions(vec![
        file(1, "ata reunião.pdf", "pt", &text)
            .folders(&["Raiz", "Diretoria"])
            .family(7),
        file(2, "ata reunião.pdf", "pt", &text)
            .folders(&["Raiz", "Secretaria"])
            .family(7),
    ]);
    let asked: Vec<_> = made
        .iter()
        .filter(|q| q.kind == QueryKind::Copies)
        .collect();
    // One family gives one question of a kind.
    assert_eq!(asked.len(), 1);
    let question = asked[0];
    assert_eq!(question.answer, AnswerUnit::File);
    let (only, target) = if question.text.starts_with("diretoria") {
        ("diretoria", 1)
    } else {
        ("secretaria", 2)
    };
    assert_eq!(question.targets, [target]);
    assert_eq!(question.text, format!("{only} ata reunião"));
}

const SENTENCE: &str =
    "Depois da chuva o engenheiro vistoriou a barragem principal e anotou infiltração.";

fn sentence_vocabulary() -> File {
    vocabulary(
        92,
        "pt",
        "depois chuva engenheiro vistoriou barragem principal anotou infiltração",
    )
}

#[test]
fn a_content_question_has_the_longest_words_of_a_sentence() {
    let made = questions(vec![
        file(1, "a.pdf", "pt", &["Capa.", SENTENCE]),
        sentence_vocabulary(),
    ]);
    let question = one(&made, QueryKind::Content, 1);
    assert!((3..=5).contains(&query_words(&question.text)));
    assert!(in_order(SENTENCE, &question.text));
    assert!(question.text.contains("infiltração"));
    assert!(!words_of(&question.text).contains(&"da"));
    assert_eq!(question.evidence, Some((1, 1)));
}

#[test]
fn a_content_question_does_not_come_from_the_first_passage() {
    let made = questions(vec![
        file(1, "a.pdf", "pt", &[SENTENCE]),
        sentence_vocabulary(),
    ]);
    assert_eq!(count_per_kind(&made)[&QueryKind::Content], 0);
}

#[test]
fn a_scan_question_comes_from_recognized_text_also_of_the_first_passage() {
    let made = questions(vec![
        file(1, "a.pdf", "pt", &[SENTENCE]).recognized(),
        sentence_vocabulary(),
    ]);
    let question = one(&made, QueryKind::Scan, 1);
    assert!(in_order(SENTENCE, &question.text));
    assert_eq!(question.evidence, Some((1, 0)));
}

#[test]
fn a_question_of_another_language_keeps_that_language() {
    let spanish = "El ingeniero revisó cuidadosamente la tubería principal durante la mañana.";
    let made = questions(vec![
        file(1, "a.pdf", "es-ES", &["Portada.", spanish]),
        vocabulary(
            93,
            "es",
            "ingeniero revisó cuidadosamente tubería principal durante mañana",
        ),
    ]);
    let question = one(&made, QueryKind::OtherLanguages, 1);
    assert_eq!(question.language, "es");
    assert!(in_order(spanish, &question.text));
    // The words of Portuguese and English are not those of this file.
    assert!(made.iter().all(|q| q.kind == QueryKind::OtherLanguages));
}

#[test]
fn a_number_swapped_question_has_the_other_number_of_a_known_word() {
    let sentence = "Os relatórios semestrais descrevem cuidadosamente barragem vistoriada ontem.";
    // The other number is known too: two files have it.
    let others = "relatório semestral barragens vistoriadas";
    let made = questions(vec![
        file(1, "a.pdf", "pt", &["Capa.", sentence]),
        vocabulary(
            94,
            "pt",
            "relatórios semestrais descrevem cuidadosamente barragem vistoriada",
        ),
        vocabulary(88, "pt", others),
        vocabulary(89, "pt", others),
    ]);
    let question = one(&made, QueryKind::NumberSwapped, 1);
    let swapped = words_of(&question.text)
        .iter()
        .filter(|word| !words_of(&fold(sentence).replace('.', "")).contains(&fold(word).as_str()))
        .count();
    assert!((1..=2).contains(&swapped));
}

#[test]
fn a_function_words_question_keeps_the_small_words_between() {
    let sentence = "Precisamos revisar o controle de estoque da oficina antes da auditoria.";
    let made = questions(vec![
        file(1, "a.pdf", "pt", &["Capa.", sentence]),
        vocabulary(
            95,
            "pt",
            "precisamos revisar controle estoque oficina antes auditoria",
        ),
    ]);
    let question = one(&made, QueryKind::FunctionWords, 1);
    let words = words_of(&question.text);
    assert!(words.len() <= 7);
    assert!(words.iter().any(|word| ["o", "de", "da"].contains(word)));
    assert!(
        sentence
            .to_lowercase()
            .replace(" antes", "")
            .contains(&question.text)
            || in_order(sentence, &question.text)
    );
}

#[test]
fn a_data_question_has_a_value_of_the_same_passage() {
    let made = questions(vec![
        file(1, "a.csv", "", &["fornecedor,parafusos,48213"]),
        vocabulary(96, "pt", "fornecedor parafusos"),
    ]);
    let question = one(&made, QueryKind::Data, 1);
    let words = words_of(&question.text);
    assert!(words.contains(&"48213"));
    assert!((2..=3).contains(&words.len()));
}

/// Files of which some give a phrase in quotes and some a word with a minus.
fn phrase_files() -> Vec<File> {
    let mut files = Vec::new();
    for number in 1..=8 {
        // Each target has two words of its own and two that a rival also has.
        let [a, b, c, d] = ["alfa", "beta", "gama", "delta"].map(|word| {
            format!(
                "{word}{}",
                [
                    "um", "dois", "tres", "quatro", "cinco", "seis", "sete", "oito"
                ][number as usize - 1]
            )
        });
        let target = format!("{a} {b} {c}");
        let rival = format!("{a} {b}, {d}");
        files.push(file(number, "t.txt", "pt", &[&target]));
        files.push(file(number + 20, "r.txt", "pt", &[&rival]));
        files.push(vocabulary(number + 40, "pt", &format!("{c} {d}")));
    }
    files
}

#[test]
fn quotes_and_minus_questions_have_a_phrase_or_a_word_to_leave_out() {
    let files = phrase_files();
    let made = questions(files.clone());
    let asked: Vec<_> = made
        .iter()
        .filter(|q| q.kind == QueryKind::QuotesAndMinus)
        .collect();
    let quoted: Vec<_> = asked.iter().filter(|q| q.text.contains('"')).collect();
    let minus: Vec<_> = asked.iter().filter(|q| q.text.contains(" -")).collect();
    assert!(!quoted.is_empty() && !minus.is_empty());
    assert_eq!(quoted.len() + minus.len(), asked.len());
    for question in asked {
        check_only_answer(&files, question);
    }
}

#[test]
fn a_code_number_question_has_the_number_of_one_family() {
    let made = questions(vec![
        file(1, "a.pdf", "pt", &["Nota fiscal NF-e 004512 emitida."]),
        file(2, "processo 2021.03.00417.pdf", "pt", &["Autos."]),
        file(3, "b.pdf", "pt", &["Peça E-1234 trocada."]),
        file(4, "c.pdf", "pt", &["Peça E-1234 devolvida."]),
    ]);
    let invoice = one(&made, QueryKind::CodeNumber, 1);
    assert_eq!(invoice.evidence, Some((1, 0)));
    assert!(invoice.text.ends_with("nf-e 004512") || invoice.text.ends_with("NF-e 004512"));
    let process = one(&made, QueryKind::CodeNumber, 2);
    assert!(process.text.contains("2021.03.00417"));
    // The number is in the name, and no passage has it.
    assert_eq!(process.evidence, None);
    // Two families have this number.
    assert!(of(&made, QueryKind::CodeNumber, 3).is_empty());
}

#[test]
fn a_typed_filter_question_needs_the_filter() {
    let both = "contrato locação";
    let made = questions(vec![
        file(1, "a.pdf", "pt", &[both]),
        file(2, "b.docx", "pt", &[both]),
    ]);
    let question = one(&made, QueryKind::TypedFilter, 1);
    assert_eq!(question.text, "contrato locação ext:pdf");
    assert_eq!(question.targets, [1]);
    // Without a file of another kind, the filter would do nothing.
    let alone = questions(vec![
        file(1, "a.pdf", "pt", &[both]),
        vocabulary(97, "pt", both),
    ]);
    assert_eq!(count_per_kind(&alone)[&QueryKind::TypedFilter], 0);
}

#[test]
fn a_kind_without_candidates_gives_none_and_says_so() {
    let made = questions(vec![file(1, "foto serra.jpg", "", &[])]);
    let counts = count_per_kind(&made);
    assert_eq!(counts.len(), RULE_KINDS.len());
    assert_eq!(counts[&QueryKind::NoText], 1);
    assert_eq!(counts.values().sum::<usize>(), 1);
}

#[test]
fn a_source_that_gives_a_number_twice_is_refused() {
    let files = vec![
        file(1, "segredo.pdf", "pt", &["confidencial"]),
        file(1, "outro.pdf", "pt", &["texto"]),
    ];
    assert!(make_questions(&Source(files), 10, SEED).is_err());
}

#[test]
fn no_word_of_a_file_is_in_an_error_or_a_debug_text() {
    let secret = vec![
        file(1, "segredo.pdf", "pt", &["confidencial"]),
        file(1, "segredo.pdf", "pt", &["confidencial"]),
    ];
    let error = make_questions(&Source(secret), 10, SEED).unwrap_err();
    for text in [format!("{error:?}"), error.to_string()] {
        assert!(!text.contains("segredo") && !text.contains("confidencial"));
    }
    let made = questions(vec![file(1, "segredo absoluto.jpg", "", &[])]);
    let debug = format!("{made:?}");
    assert!(debug.contains("NoText"));
    assert!(!debug.contains("segredo") && !debug.contains("absoluto"));
}

// ------------------------------------------------------- generated sources

/// `splitmix64`, so that the sources need no dependency.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((value ^ (value >> 31)) % limit as u64) as usize
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

/// What a generated source is made of.
struct Shape<'a> {
    files: usize,
    words: &'a [&'a str],
    passages: usize,
    sentence: usize,
}

const SMALL: [&str; 34] = [
    "relatório",
    "relatórios",
    "obra",
    "obras",
    "contrato",
    "contratos",
    "barragem",
    "barragens",
    "Controle",
    "estoque",
    "oficina",
    "parecer",
    "vistoria",
    "engenheiro",
    "city",
    "cities",
    "report",
    "invoice",
    "item",
    "itens",
    "de",
    "da",
    "o",
    "the",
    "of",
    "para",
    "E-1234",
    "004512",
    "2021",
    "NF-e",
    "AB99812",
    "orçamento",
    "Orcamento",
    "xyzzy",
];

fn generated(seed: u64, shape: &Shape<'_>) -> Vec<File> {
    let mut random = Random(seed);
    let mut files: Vec<File> = Vec::new();
    let folders = [
        "Acervo",
        "Projetos",
        "Diretoria",
        "Secretaria",
        "Antigos",
        "contrato",
    ];
    for number in 1..=shape.files as u32 {
        let extension = random.pick(&["pdf", "pdf", "docx", "txt", "csv", "rs", "jpg"]);
        let language = random.pick(&["pt", "pt", "pt", "en", "es", ""]);
        let name: Vec<&str> = (0..=random.below(3))
            .map(|_| random.pick(shape.words))
            .collect();
        let mut passages = Vec::new();
        if extension != "jpg" {
            for _ in 0..=random.below(shape.passages) {
                let mut passage = String::new();
                for i in 0..2 + random.below(shape.sentence) {
                    if i > 0 {
                        passage.push_str(random.pick(&[" ", " ", " ", " ", ", ", ". ", "\n"]));
                    }
                    passage.push_str(random.pick(shape.words));
                }
                passages.push(passage);
            }
        }
        let texts: Vec<&str> = passages.iter().map(String::as_str).collect();
        let mut made = file(
            number,
            &format!("{}.{extension}", name.join(random.pick(&[" ", "_", "-"]))),
            language,
            &texts,
        );
        made.folders = vec!["Raiz".into()];
        made.folders
            .extend((0..random.below(3)).map(|_| random.pick(&folders).to_string()));
        made.recognized = random.below(6) == 0;
        // Exact copies have the same text in another place or under another name.
        if !files.is_empty() && random.below(6) == 0 {
            let copied = &files[random.below(files.len())];
            made.family = copied.family;
            made.passages.clone_from(&copied.passages);
            made.language.clone_from(&copied.language);
            made.recognized = copied.recognized;
            if random.below(2) == 0 {
                made.stem.clone_from(&copied.stem);
            }
        }
        files.push(made);
    }
    files
}

fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

fn tokens(text: &str) -> BTreeSet<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// The words of a name, also split at a small letter before a capital.
fn name_tokens(stem: &str) -> BTreeSet<String> {
    let mut spaced = String::new();
    let mut small = false;
    for c in stem.chars() {
        if small && c.is_uppercase() {
            spaced.push(' ');
        }
        small = c.is_lowercase();
        spaced.push(c);
    }
    tokens(stem).into_iter().chain(tokens(&spaced)).collect()
}

fn everything(file: &File) -> BTreeSet<String> {
    let mut all = name_tokens(&file.stem);
    all.extend(file.folders.iter().flat_map(|f| name_tokens(f)));
    all.extend(file.passages.iter().flat_map(|p| tokens(p)));
    all
}

/// The slow and simple second implementation of "the targets are the only
/// answer".
fn check_only_answer(files: &[File], question: &DeskQuestion) {
    let mut extension = None;
    let mut without = None;
    let mut typed = Vec::new();
    for item in question.text.split_whitespace() {
        if let Some(wanted) = item.strip_prefix("ext:") {
            extension = Some(wanted);
        } else if let Some(word) = item.strip_prefix('-') {
            without = Some(fold(word));
        } else {
            typed.push(item);
        }
    }
    let words = tokens(&typed.join(" "));
    let targets: Vec<&File> = files
        .iter()
        .filter(|f| question.targets.contains(&f.number))
        .collect();
    assert!(!targets.is_empty(), "{question:?} has no target");
    let kind = question.kind;
    assert!(!words.is_empty(), "{kind:?} has no words");
    // One of the targets has the words; a swapped word is in none.
    assert!(
        kind == QueryKind::NumberSwapped || targets.iter().any(|t| words.is_subset(&everything(t))),
        "no target of {kind:?} has all words"
    );
    let in_one_place = |f: &File| {
        words.is_subset(&name_tokens(&f.stem))
            || f.passages.iter().any(|p| words.is_subset(&tokens(p)))
    };
    for other in files {
        let rival = if question.answer == AnswerUnit::File {
            other.number != question.targets[0] && words.is_subset(&everything(other))
        } else {
            targets.iter().all(|t| t.family != other.family)
                && extension.is_none_or(|wanted| other.extension == wanted)
                && without
                    .as_ref()
                    .is_none_or(|w| !everything(other).contains(w))
                && in_one_place(other)
        };
        assert!(
            !rival,
            "file {} also answers a {kind:?}: {:?} {words:?}",
            other.number, question.text
        );
    }
    if let Some(word) = &without {
        assert!(targets.iter().all(|t| !everything(t).contains(word)));
        assert!(files.iter().any(|f| f.passages.iter().any(|p| {
            let found = tokens(p);
            words.is_subset(&found) && found.contains(word)
        })));
    }
    if let Some(wanted) = extension {
        assert!(targets.iter().all(|t| t.extension == wanted));
        assert!(files.iter().any(
            |f| f.extension != wanted && f.passages.iter().any(|p| words.is_subset(&tokens(p)))
        ));
    }
    if let Some((number, passage)) = question.evidence {
        let file = files.iter().find(|f| f.number == number).unwrap();
        assert!(passage < file.passages.len().max(1));
    }
}

// SPEC-0004-R31
#[test]
fn the_target_is_the_only_family_with_the_words() {
    let mut made_of_kind: BTreeMap<QueryKind, usize> = BTreeMap::new();
    for seed in 0..600 {
        // Few files with few words collide often; more words give more kinds.
        let extra: Vec<String> = (0..seed % 7 * 12)
            .map(|i| format!("termo{}", letters(i)))
            .collect();
        let words: Vec<&str> = SMALL
            .iter()
            .copied()
            .chain(extra.iter().map(String::as_str))
            .collect();
        let shape = Shape {
            files: 4 + seed as usize % 20,
            words: &words,
            passages: 5,
            sentence: 24,
        };
        let files = generated(seed, &shape);
        for question in make_questions(&Source(files.clone()), 8, SEED).unwrap() {
            check_only_answer(&files, &question);
            assert_eq!(question.answer, question.kind.answer());
            *made_of_kind.entry(question.kind).or_default() += 1;
        }
    }
    // The property means nothing for a kind that was never made.
    let never: Vec<_> = RULE_KINDS
        .iter()
        .filter(|kind| !made_of_kind.contains_key(kind))
        .collect();
    assert!(never.is_empty(), "never made: {never:?}");
}

/// A word of letters only, for a number.
fn letters(mut number: u64) -> String {
    let mut word = String::new();
    for _ in 0..3 {
        word.push(char::from(b'a' + (number % 26) as u8));
        number /= 26;
    }
    word
}

fn many_words() -> Vec<String> {
    let syllables = [
        "ba", "ce", "di", "fo", "gu", "la", "me", "ni", "po", "ru", "sa", "te",
    ];
    let mut words = Vec::new();
    for a in syllables {
        for b in syllables {
            for c in &syllables[..4] {
                words.push(format!("{a}{b}{c}"));
                words.push(format!("{a}{b}{c}s"));
            }
        }
    }
    words
}

/// A source large enough for every kind.
fn large(files: usize) -> Vec<File> {
    let words = many_words();
    let mut words: Vec<&str> = words.iter().map(String::as_str).collect();
    words.extend(["de", "da", "o", "para", "de", "da"].repeat(words.len() / 30));
    let shape = Shape {
        files,
        words: &words,
        passages: 6,
        sentence: 40,
    };
    let mut made = generated(11, &shape);
    let mut random = Random(5);
    for file in &mut made {
        // A word of one name and a number of one file: one word finds them.
        if random.below(4) == 0 {
            file.stem = format!("{} uni{}", file.stem, letters(file.family));
        }
        if random.below(4) == 0
            && let Some(passage) = file.passages.first_mut()
        {
            passage.push_str(&format!("\nPROC-{:06}", file.family));
        }
        // Numbers, and names that are not all words.
        if random.below(3) == 0
            && let Some(passage) = file.passages.first_mut()
        {
            passage.push_str(&format!("\nNF-e {:06}", file.family));
        }
        // Spanish files long enough for a sentence.
        if file.language.as_deref() == Some("es") {
            file.passages.push(
                words[..600]
                    .chunks(12)
                    .nth(random.below(40))
                    .unwrap()
                    .join(" "),
            );
        }
    }
    made
}

#[test]
fn the_same_seed_gives_the_same_questions() {
    let mut files = large(300);
    let first = make_questions(&Source(files.clone()), 20, SEED).unwrap();
    assert!(first.len() > 200);
    assert_eq!(
        first,
        make_questions(&Source(files.clone()), 20, SEED).unwrap()
    );
    let mut random = Random(3);
    for i in (1..files.len()).rev() {
        files.swap(i, random.below(i + 1));
    }
    assert_eq!(
        first,
        make_questions(&Source(files.clone()), 20, SEED).unwrap()
    );
    files.reverse();
    assert_eq!(
        first,
        make_questions(&Source(files.clone()), 20, SEED).unwrap()
    );
    assert_ne!(
        first,
        make_questions(&Source(files), 20, "another").unwrap()
    );
}

#[test]
fn the_lengths_follow_real_use() {
    let made = make_questions(&Source(large(1500)), 40, SEED).unwrap();
    let mut lengths = [0_usize; 5];
    for question in &made {
        lengths[query_words(&question.text).clamp(1, 5) - 1] += 1;
    }
    for (length, (count, wanted)) in lengths.iter().zip([9, 23, 25, 23, 20]).enumerate() {
        let share = count * 100 / made.len();
        assert!(
            share.abs_diff(wanted) <= 5,
            "{} words: {share} %, not {wanted} %",
            length + 1
        );
    }
}

#[test]
fn a_family_gives_at_most_one_question_of_a_kind_and_three_in_all() {
    let files = large(60);
    let made = make_questions(&Source(files.clone()), 100, SEED).unwrap();
    let family = |number: u32| files.iter().find(|f| f.number == number).unwrap().family;
    let mut all: BTreeMap<u64, usize> = BTreeMap::new();
    let mut of_kind = BTreeSet::new();
    for question in &made {
        // A name question may target several families; it is drawn from one.
        if matches!(question.kind, QueryKind::Name | QueryKind::NoText) {
            continue;
        }
        let drawn = family(question.targets[0]);
        *all.entry(drawn).or_default() += 1;
        assert!(
            of_kind.insert((question.kind, drawn)),
            "{:?}",
            question.kind
        );
    }
    assert!(all.values().all(|count| *count <= 3));
    assert!(all.values().any(|count| *count == 3));
}

#[test]
fn a_language_with_few_files_still_gets_30_percent() {
    let mut files = large(600);
    for (at, file) in files.iter_mut().enumerate() {
        if file.language.as_deref() != Some("es") {
            file.language = Some(if at % 12 == 0 { "en" } else { "pt" }.into());
        }
    }
    let made = make_questions(&Source(files), 10, SEED).unwrap();
    for kind in [QueryKind::Content, QueryKind::Name, QueryKind::Folder] {
        let asked: Vec<_> = made.iter().filter(|q| q.kind == kind).collect();
        let english = asked.iter().filter(|q| q.language == "en").count();
        assert_eq!((asked.len(), english), (10, 3), "{kind:?}");
    }
}

#[test]
fn proportions_are_the_shares_of_the_files() {
    let long: Vec<&str> = vec!["texto"; 60];
    let files = vec![
        file(1, "relatorioFinal.pdf", "pt", &long).family(1),
        file(2, "copia.pdf", "pt", &long).family(1),
        file(3, "lei2021.docx", "pt", &["a", "b"]),
        file(4, "main.rs", "", &["fn main() {}"]),
        file(5, "dados.csv", "", &["1,2"]),
        file(6, "foto.jpg", "", &[]),
        file(7, "igual.jpg", "", &[]).family(7),
        file(8, "igual.jpg", "", &[]).family(7),
    ];
    let found = proportions(&Source(files)).unwrap();
    assert_eq!((found.files, found.passages), (8, 124));
    assert_eq!(found.documents, 3.0 / 8.0);
    assert_eq!(found.code, 1.0 / 8.0);
    assert_eq!(found.data, 1.0 / 8.0);
    assert_eq!(found.images, 3.0 / 8.0);
    // The copies without text do not count.
    assert_eq!(found.copies_with_text, 2.0 / 8.0);
    assert_eq!(found.without_passages, 3.0 / 8.0);
    assert_eq!(found.passages_in_long_files, 120.0 / 124.0);
    assert_eq!(found.glued_names, 1.0 / 3.0);
    assert_eq!(found.letters_and_digits_names, 1.0 / 3.0);
}

#[test]
fn the_kind_of_a_file_is_that_of_its_extension() {
    for (extension, kind) in [
        ("RS", FileKind::Code),
        ("f90", FileKind::Code),
        ("yaml", FileKind::Data),
        ("jpeg", FileKind::Image),
        ("pdf", FileKind::Document),
        ("", FileKind::Document),
    ] {
        assert_eq!(FileKind::of_extension(extension), kind, "{extension}");
    }
}

// ---------------------------------------------------------- the size of a desk

/// A word of a large vocabulary: the first ones are the common ones.
fn desk_word(random: &mut Random, out: &mut String) {
    const SYLLABLES: [&str; 20] = [
        "ba", "ce", "di", "fo", "gu", "la", "me", "ni", "po", "ru", "sa", "te", "vi", "zo", "ção",
        "men", "tra", "con", "par", "lis",
    ];
    match random.below(100) {
        0..30 => out.push_str(random.pick(&["de", "da", "do", "o", "a", "que", "para", "the"])),
        30..34 => out.push_str(&random.below(1_000_000).to_string()),
        34..35 => out.push_str(&format!("AB-{}", random.below(10_000_000))),
        _ => {
            // Ranks spread evenly over the powers of two: close to the law of
            // Zipf, up to 160,000 words.
            let power = random.below(18);
            let mut rank = (1 << power) + random.below(1 << power);
            loop {
                out.push_str(SYLLABLES[rank % SYLLABLES.len()]);
                rank /= SYLLABLES.len();
                if rank == 0 {
                    break;
                }
            }
            out.push_str(SYLLABLES[power]);
            if random.below(5) == 0 {
                out.push('s');
            }
        }
    }
}

fn desk_text(random: &mut Random, words: usize) -> String {
    let mut text = String::new();
    for i in 0..words {
        if i > 0 {
            text.push_str(if i % 14 == 0 { ". " } else { " " });
        }
        desk_word(random, &mut text);
    }
    text
}

/// 40,000 files, 600,000 passages, and about 500 MB of text.
fn desk() -> Vec<File> {
    const FILES: u32 = 40_000;
    let mut random = Random(17);
    let mut files: Vec<File> = Vec::with_capacity(FILES as usize);
    let mut passages = 600_000_usize;
    for number in 1..=FILES {
        let extension = match number % 20 {
            0 => "jpg",
            1..=3 => "docx",
            4 => "csv",
            5 => "rs",
            6 => "txt",
            _ => "pdf",
        };
        // One file in a hundred is long.
        let wanted = match extension {
            "jpg" => 0,
            _ if number % 100 == 7 => 600,
            _ => 1 + random.below(18),
        };
        let left = (FILES - number) as usize;
        let wanted = if left == 0 {
            passages
        } else {
            wanted.min(passages)
        };
        passages -= wanted;
        let text: Vec<String> = (0..wanted)
            .map(|at| {
                let mut text = String::new();
                if at == 0 {
                    text = desk_text(&mut random, 6);
                    text.push('\n');
                }
                let words = 60 + random.below(120);
                text.push_str(&desk_text(&mut random, words));
                text
            })
            .collect();
        let name = desk_text(&mut random, 2 + number as usize % 4).replace(". ", " ");
        let mut made = file(number, "x", "pt", &[]);
        made.stem = name;
        made.extension = extension.to_string();
        made.passages = text;
        made.language = match number % 20 {
            0..=2 => None,
            3 => Some("es".into()),
            4..=7 => Some("en".into()),
            _ => Some("pt".into()),
        };
        made.recognized = number % 10 == 9;
        made.folders = vec![
            "Raiz".into(),
            desk_text(&mut random, 1),
            format!("{} {}", desk_text(&mut random, 1), random.below(30)),
        ];
        if number % 12 == 0 {
            let copied = &files[random.below(files.len())];
            made.family = copied.family;
            made.passages.clone_from(&copied.passages);
            made.language.clone_from(&copied.language);
        }
        files.push(made);
    }
    files
}

#[test]
#[ignore = "measures the time"]
#[allow(clippy::print_stdout)]
fn the_questions_of_a_whole_desk_are_made_within_the_limits() {
    let source = Source(desk());
    let passages: usize = source.0.iter().map(|f| f.passages.len()).sum();
    let bytes: usize = source
        .0
        .iter()
        .flat_map(|f| &f.passages)
        .map(String::len)
        .sum();
    println!(
        "{} files, {passages} passages, {} MB of text",
        source.0.len(),
        bytes / 1_000_000
    );
    let sampler: Arc<dyn RssSampler> = Arc::new(ProcessRss);
    let before = sampler.rss_bytes().unwrap_or(0);
    let monitor = RssMonitor::start(sampler, Duration::from_millis(20));
    let started = Instant::now();
    let made = make_questions(&source, 200, SEED).unwrap();
    let elapsed = started.elapsed();
    let peak = monitor.finish().into_iter().max().unwrap_or(0);
    println!(
        "{} questions in {elapsed:?}; source {} MB, the maker {} MB more",
        made.len(),
        before / 1_000_000,
        peak.saturating_sub(before) / 1_000_000
    );
    println!("{:?}", count_per_kind(&made));
    let mut lengths = [0_usize; 5];
    for question in &made {
        lengths[query_words(&question.text).clamp(1, 5) - 1] += 1;
    }
    println!("lengths {lengths:?}");
    let started = Instant::now();
    let found = proportions(&source).unwrap();
    println!("proportions in {:?}: {found:?}", started.elapsed());
    assert!(elapsed < Duration::from_secs(180));
    assert!(peak.saturating_sub(before) < 1_500_000_000);
}
