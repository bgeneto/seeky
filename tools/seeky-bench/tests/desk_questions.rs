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
    left_out: bool,
}

impl File {
    fn left_out(mut self) -> Self {
        self.left_out = true;
        self
    }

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
        left_out: false,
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
                may_be_asked_about: !file.left_out,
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

// SPEC-0004-R31
#[test]
fn a_question_of_two_places_has_no_rival_with_the_words_apart() {
    // A rival has the words of the name or title together, and the two words
    // of the detail together in one passage.
    for (kind, name, known) in [
        (
            QueryKind::NameAndDetail,
            "parecer trator.pdf",
            ["parecer", "trator"],
        ),
        (
            QueryKind::TitleAndDetail,
            "d.pdf",
            ["Regulamento", "Arborização"],
        ),
    ] {
        let first = if kind == QueryKind::NameAndDetail {
            "Capa."
        } else {
            TITLE
        };
        let together = known.join(" ");
        let files = || {
            let mut files = detail_files(name, first);
            files.push(title_vocabulary());
            files
        };
        let asked = |more: File| {
            let mut all = files();
            all.push(more);
            of(&questions(all), kind, 1)
                .iter()
                .map(|question| query_words(&question.text))
                .collect::<Vec<_>>()
        };
        let detail = "Vazamento da hidráulica.";
        let none: [usize; 0] = [];

        // The words of the title are not in the first passage, where they
        // would be its title too. In another passage, in the name, in a
        // folder, and in a folder and the name together.
        let in_passage = file(2, "antigo.pdf", "pt", &["Capa.", &together, detail]);
        assert_eq!(asked(in_passage), none, "{kind:?}");
        let in_name = file(2, &format!("{together}.pdf"), "pt", &["Capa.", detail]);
        assert_eq!(asked(in_name), none, "{kind:?}");
        let in_folder = file(2, "antigo.pdf", "pt", &["Capa.", detail]).folders(&["R", &together]);
        assert_eq!(asked(in_folder), none, "{kind:?}");
        let in_path = file(2, &format!("{}.pdf", known[1]), "pt", &["Capa.", detail])
            .folders(&["R", known[0]]);
        assert_eq!(asked(in_path), none, "{kind:?}");
        // All words in one name, and none in the text.
        let all_named = format!("{together} hidráulica vazamento.pdf");
        assert_eq!(
            asked(file(2, &all_named, "pt", &["Capa."])),
            none,
            "{kind:?}"
        );

        // The two words of the detail are never in one passage.
        let apart = ["Capa.", &together, "Troca hidráulica.", "Vazamento."];
        assert_eq!(
            asked(file(2, "antigo.pdf", "pt", &apart)).len(),
            1,
            "{kind:?}"
        );
        // The detail is in one passage, but each word of the name or title
        // stands alone: one of them is not enough for the rival.
        let scattered = ["Capa.", known[0], known[1], detail];
        assert_eq!(
            asked(file(2, "antigo.pdf", "pt", &scattered)),
            [4],
            "{kind:?}"
        );

        // A copy of the target stays a target.
        let mut all = files();
        let mut copy = all[0].clone();
        copy.number = 2;
        all.push(copy);
        let made = questions(all);
        assert_eq!(one(&made, kind, 1).targets, [1, 2], "{kind:?}");
    }
}

// SPEC-0004-R31
#[test]
fn a_file_that_is_left_out_gives_no_question_and_stays_a_rival() {
    // No question from it, though no other file has its words.
    let made = questions(vec![
        file(1, "orçamento piscina.pdf", "pt", &["texto"]).left_out(),
        file(2, "piscina coberta.pdf", "pt", &["texto"]),
    ]);
    assert!(of(&made, QueryKind::Name, 1).is_empty());
    // `piscina` alone is also the other file.
    assert_ne!(one(&made, QueryKind::Name, 2).text, "piscina");

    // A family on both sides: the file outside gives the question, and each
    // copy is a target.
    let made = questions(vec![
        file(1, "ata obra.pdf", "pt", &["texto"])
            .family(7)
            .left_out(),
        file(2, "ata obra.pdf", "pt", &["texto"]).family(7),
    ]);
    let asked: Vec<_> = made.iter().filter(|q| q.kind == QueryKind::Name).collect();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].targets, [1, 2]);

    // Its words are known words.
    let body = format!("\n{TITLE}\n\nTexto.");
    let made = questions(vec![
        file(1, "doc.pdf", "pt", &[&body]),
        title_vocabulary().left_out(),
    ]);
    assert_eq!(of(&made, QueryKind::Title, 1).len(), 1);
}

// The languages of the questions are those of the files that can give one.
#[test]
fn a_file_that_is_left_out_has_no_share_of_the_languages() {
    let mut files = large(600);
    for file in &mut files {
        if file.language.as_deref() != Some("es") {
            file.language = Some(if file.family % 2 == 0 { "en" } else { "pt" }.into());
        }
    }
    let number = u32::try_from(files.len()).unwrap();
    files.extend((1..=3000).map(|at| file(number + at, "zz.txt", "en", &["outro"]).left_out()));
    let made = make_questions(&Source(files.clone()), 10, SEED).unwrap();
    let english = made
        .iter()
        .filter(|q| q.kind == QueryKind::Content)
        .filter(|q| {
            let target = files.iter().find(|f| f.number == q.targets[0]);
            target.unwrap().language.as_deref() == Some("en")
        })
        .count();
    assert_eq!(english, 5);
}

// SPEC-0003-R46
#[test]
fn the_order_of_the_files_changes_no_question() {
    let mut random = Random(23);
    for seed in 0..300 {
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
        let mut files = generated(seed, &shape);
        // A copy can have another language than the file that it copies, and
        // some files are left out.
        for file in &mut files {
            if file.family != u64::from(file.number) && random.below(2) == 0 {
                file.language = Some(random.pick(&["pt", "en", "es"]).to_string());
            }
            file.left_out = random.below(8) == 0;
        }
        let first = make_questions(&Source(files.clone()), 8, SEED).unwrap();
        for _ in 0..3 {
            for i in (1..files.len()).rev() {
                files.swap(i, random.below(i + 1));
            }
            assert_eq!(
                first,
                make_questions(&Source(files.clone()), 8, SEED).unwrap(),
                "desk {seed}"
            );
        }
    }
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

const SPANISH_TITLE: &str = "Reglamento Municipal de Arbolado Urbano";

// SPEC-0004-R31
#[test]
fn another_language_is_asked_by_the_title_and_by_the_text() {
    let sentence = "El ingeniero revisó cuidadosamente la tubería principal durante la mañana.";
    let made = questions(vec![
        file(1, "a.pdf", "es", &[SPANISH_TITLE, sentence]),
        vocabulary(93, "es", "reglamento municipal arbolado urbano"),
        vocabulary(
            94,
            "es",
            "ingeniero revisó cuidadosamente tubería principal durante mañana",
        ),
    ]);
    let asked = of(&made, QueryKind::OtherLanguages, 1);
    assert_eq!(asked.len(), 2);
    for (passage, text) in [(0, SPANISH_TITLE), (1, sentence)] {
        let question = asked
            .iter()
            .find(|question| question.evidence == Some((1, passage)))
            .unwrap();
        assert!(in_order(text, &question.text), "{passage}");
        assert_eq!(question.language, "es");
        assert_eq!(question.targets, [1]);
    }
}

// SPEC-0004-R31
#[test]
fn half_of_the_questions_of_another_language_have_words_of_the_title() {
    // Ten files without a title, and one with a title and a text.
    let sentences: Vec<String> = (0..11)
        .map(|at| {
            let word = |stem: &str| format!("{stem}{}", letters(at));
            let words = ["puente", "camino", "molino", "huerto", "granja", "bosque"];
            format!(
                "El {} de la {} y el {}.",
                words.map(word).join(" "),
                word("torre"),
                word("faro")
            )
        })
        .collect();
    let mut files: Vec<File> = (1..=10)
        .map(|number| {
            let text = sentences[number as usize].as_str();
            file(number, "a.pdf", "es", &["Portada.", text])
        })
        .collect();
    files.push(file(11, "b.pdf", "es", &[SPANISH_TITLE, &sentences[0]]));
    let mut known = sentences.join(" ").replace('.', "");
    known.push_str(" reglamento municipal arbolado urbano");
    files.push(vocabulary(95, "es", &known));
    let made = make_questions(&Source(files), 2, SEED).unwrap();
    let asked: Vec<_> = made
        .iter()
        .filter(|q| q.kind == QueryKind::OtherLanguages)
        .collect();
    assert_eq!(asked.len(), 2);
    let by_title = asked.iter().filter(|q| q.evidence == Some((11, 0))).count();
    assert_eq!(by_title, 1);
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

/// The longest words stand at the end of the first line and at the start of
/// the second, so that words from both lines would be picked.
const TWO_LINES: &str = "a equipe da obra vistoriou com calma o talude da barragem preocupante\n\
    na infiltração extraordinária apareceu no dreno de pedra junto ao muro";

const TWO_SPANISH_LINES: &str = "el equipo de la obra revisó con calma el talud de la presa preocupante\n\
    en filtración extraordinaria apareció junto al drenaje de piedra del muro";

fn two_lines_vocabulary() -> Vec<File> {
    let singular = "equipe obra vistoriou calma talude barragem preocupante infiltração \
                    extraordinária apareceu dreno pedra junto muro";
    // The other numbers are known too: two files have them.
    let plural = "barragens preocupantes infiltrações extraordinárias";
    let spanish = "equipo obra revisó calma talud presa preocupante filtración \
                   extraordinaria apareció junto drenaje piedra muro";
    vec![
        vocabulary(80, "pt", singular),
        vocabulary(81, "pt", plural),
        vocabulary(82, "pt", plural),
        vocabulary(83, "es", spanish),
    ]
}

#[test]
fn remembered_words_stand_in_one_line_of_code_or_of_a_text_without_sentences() {
    // A full stop makes no sentences of the lines of code.
    for (name, end) in [("a.txt", ""), ("a.rs", ".")] {
        let portuguese = format!("{TWO_LINES}{end}");
        let spanish = format!("{TWO_SPANISH_LINES}{end}");
        let target = |language: &str, body: &str| file(1, name, language, &["Capa", body]);
        for (kind, language, body, target) in [
            (
                QueryKind::Content,
                "pt",
                &portuguese,
                target("pt", &portuguese),
            ),
            (
                QueryKind::NumberSwapped,
                "pt",
                &portuguese,
                target("pt", &portuguese),
            ),
            (
                QueryKind::FunctionWords,
                "pt",
                &portuguese,
                target("pt", &portuguese),
            ),
            (
                QueryKind::Scan,
                "pt",
                &portuguese,
                target("pt", &portuguese).recognized(),
            ),
            (
                QueryKind::OtherLanguages,
                "es",
                &spanish,
                target("es", &spanish),
            ),
        ] {
            let mut files = two_lines_vocabulary();
            files.push(target);
            let made = questions(files);
            let question = one(&made, kind, 1);
            assert_eq!(question.language, language);
            // Without its number, since one word may be swapped.
            let stem = |word: &str| {
                let word = fold(word).replace("oes", "ao");
                word.trim_end_matches(['s', '.'])
                    .trim_end_matches(['m', 'n'])
                    .to_string()
            };
            let line_has = |line: &str| {
                let mut rest = line.split_whitespace().map(stem);
                words_of(&question.text)
                    .iter()
                    .all(|word| rest.any(|seen| seen == stem(word)))
            };
            assert!(
                body.lines().any(line_has),
                "{name}, {kind:?}: {}",
                question.text
            );
        }
    }
}

#[test]
fn a_line_of_more_than_40_words_is_cut_and_not_dropped() {
    let words = "abacate abelha acervo adubo agenda alicate almoxarife andaime anzol arame \
                 arquivo asfalto azulejo balcão balde bandeja barraca batente bigorna bloco \
                 bomba borracha broca bueiro cabide cadeado caibro caixote calçada caldeira \
                 caminhão canaleta caneta canteiro capacete carreta cartório catraca cavalete cebola \
                 cerâmica chaminé chapisco cimento cisterna cobertura colher compasso concreto corrente";
    let words: Vec<&str> = words.split_whitespace().collect();
    assert_eq!(words.len(), 50);
    let line = words.join(" ");
    let made = questions(vec![
        file(1, "a.txt", "pt", &["Capa", &line]),
        vocabulary(97, "pt", &line),
    ]);
    let question = one(&made, QueryKind::Content, 1);
    let (first, rest) = words.split_at(40);
    assert!(
        in_order(&first.join(" "), &question.text) || in_order(&rest.join(" "), &question.text),
        "{}",
        question.text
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

/// The words of each place of a passage: a sentence, or a line of a file of
/// data or code and of a text without sentences, cut after 40 words.
fn places(extension: &str, passage: &str) -> Vec<BTreeSet<String>> {
    let lines = ["csv", "rs"].contains(&extension) || !passage.contains(['.', '!', '?', ';']);
    let mut marked = passage.to_string();
    if lines {
        marked = marked.replace('\n', "|");
    } else {
        for stop in [". ", ".\n", "! ", "? ", "; ", "\n\n"] {
            marked = marked.replace(stop, "|");
        }
    }
    marked
        .split('|')
        .flat_map(|unit| {
            let all: Vec<String> = fold(unit)
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_string)
                .collect();
            all.chunks(40)
                .map(|piece| piece.iter().cloned().collect())
                .collect::<Vec<BTreeSet<String>>>()
        })
        .collect()
}

fn in_one_place_of(extension: &str, passage: &str, words: &str) -> bool {
    let words = tokens(words);
    places(extension, passage)
        .iter()
        .any(|place| words.is_subset(place))
}

/// The words that a question takes from a passage, for the kinds that take
/// them from one place.
fn words_from_the_text(kind: QueryKind, typed: &[&str]) -> Option<String> {
    let from = match kind {
        QueryKind::NameAndDetail | QueryKind::TitleAndDetail => &typed[typed.len() - 2..],
        QueryKind::Folder => &typed[1..],
        QueryKind::Data | QueryKind::QuotesAndMinus | QueryKind::TypedFilter => typed,
        // The word beside the code, and the number: the label of a code may
        // end the sentence before.
        QueryKind::CodeNumber if typed.len() > 1 && typed[0].chars().all(char::is_alphabetic) => {
            return Some(format!("{} {}", typed[0], typed[typed.len() - 1]));
        }
        _ => return None,
    };
    Some(from.join(" "))
}

/// Whether the words of the question stand side by side in the passage.
fn is_piece_of(passage: &str, question: &str) -> bool {
    let split = |text: &str| -> Vec<String> {
        fold(text)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect()
    };
    let wanted = split(question);
    split(passage)
        .windows(wanted.len())
        .any(|piece| piece == wanted)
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
        let two_places = matches!(kind, QueryKind::NameAndDetail | QueryKind::TitleAndDetail);
        let rival = if question.answer == AnswerUnit::File {
            other.number != question.targets[0] && words.is_subset(&everything(other))
        } else if two_places {
            // The last two words are the detail.
            let (known, detail) = typed.split_at(typed.len() - 2);
            let known = tokens(&known.join(" "));
            let detail = tokens(&detail.join(" "));
            let in_passage = |wanted: &BTreeSet<String>| {
                other.passages.iter().any(|p| wanted.is_subset(&tokens(p)))
            };
            let mut path = name_tokens(&other.stem);
            path.extend(other.folders.iter().flat_map(|f| name_tokens(f)));
            let apart = (known.is_subset(&path) || in_passage(&known)) && in_passage(&detail);
            targets.iter().all(|t| t.family != other.family) && (in_one_place(other) || apart)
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
        if let Some(from_text) = words_from_the_text(kind, &typed) {
            assert!(
                in_one_place_of(&file.extension, &file.passages[passage], &from_text),
                "the words of a {kind:?} are not in one place: {:?}",
                question.text
            );
        }
        if kind == QueryKind::FunctionWords {
            assert!(
                is_piece_of(&file.passages[passage], &question.text),
                "{:?} is no piece of its sentence",
                question.text
            );
        }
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
    // Exact copies have the same text, also after these changes.
    let mut texts: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for file in &mut made {
        let text = texts
            .entry(file.family)
            .or_insert_with(|| file.passages.clone());
        file.passages.clone_from(text);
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
    let mut of_kind: BTreeMap<_, usize> = BTreeMap::new();
    for question in &made {
        // A name question may target several families; it is drawn from one.
        if matches!(question.kind, QueryKind::Name | QueryKind::NoText) {
            continue;
        }
        let drawn = family(question.targets[0]);
        *all.entry(drawn).or_default() += 1;
        let count = of_kind.entry((question.kind, drawn)).or_default();
        *count += 1;
        // Another language is asked by the title and by the text.
        let most = 1 + usize::from(question.kind == QueryKind::OtherLanguages);
        assert!(*count <= most, "{:?}", question.kind);
    }
    assert!(all.values().all(|count| *count <= 3));
    assert!(all.values().any(|count| *count == 3));
}

#[test]
fn a_language_with_few_files_still_gets_30_percent() {
    let mut files = large(600);
    for file in &mut files {
        if file.language.as_deref() != Some("es") {
            file.language = Some(if file.family % 12 == 0 { "en" } else { "pt" }.into());
        }
    }
    let made = make_questions(&Source(files.clone()), 10, SEED).unwrap();
    for kind in [QueryKind::Content, QueryKind::Name, QueryKind::Folder] {
        let asked: Vec<_> = made.iter().filter(|q| q.kind == kind).collect();
        // The quotas are by the language of the file. That of a question may
        // be another one: it follows its words.
        let english = asked
            .iter()
            .filter(|q| {
                let target = files.iter().find(|f| f.number == q.targets[0]);
                target.unwrap().language.as_deref() == Some("en")
            })
            .count();
        assert_eq!((asked.len(), english), (10, 3), "{kind:?}");
    }
}

// SPEC-0004-R31
#[test]
fn a_word_that_nobody_types_is_in_no_question() {
    const RANDOM: [&str; 5] = [
        "a553a57ee96116254153f742df10d406",
        "twocuvettesthatwereneverreally",
        "4f89",
        "c351328d",
        "ab12cd34efgh",
    ];
    const TYPED: [&str; 6] = [
        "E5944",
        "dsc01587",
        "20250206",
        "0974",
        "facade",
        "relatorio2023",
    ];
    // Pictures with one word each for a name: 1 to 5, then 6 to 11.
    let mut files: Vec<File> = RANDOM
        .iter()
        .chain(&TYPED)
        .zip(1..)
        .map(|(word, number)| file(number, &format!("{word}.jpg"), "", &[]))
        .collect();
    // The deepest folder is named by a hash.
    files.push(file(20, "foto.jpg", "", &[]).folders(&["Acervo", RANDOM[0]]));
    files.push(file(21, "praia.jpg", "", &[]).folders(&["Acervo", RANDOM[0]]));
    files.push(file(30, "a.pdf", "pt", &["Pedido REF-4f89 aceito."]));
    files.push(file(31, "b.pdf", "pt", &["Pedido REF-004512 aceito."]));
    files.push(file(40, "c.csv", "", &["fornecedor,c351328d"]));
    files.push(file(41, "d.csv", "", &["parafusos,c351328d,48213"]));
    files.push(vocabulary(90, "pt", "fornecedor parafusos"));
    // A phrase of three words would have the hash in the middle.
    for number in 0..8 {
        let [a, b, c] =
            ["alfa", "beta", "gama"].map(|word| format!("{word}{}", letters(number.into())));
        let sentence = format!("{a} 4f89 {b} {c}");
        files.push(file(50 + number, "t.txt", "pt", &[&sentence]));
        files.push(vocabulary(60 + number, "pt", &format!("{a} {b} {c}")));
    }
    let made = questions(files);
    for question in &made {
        for word in RANDOM {
            assert!(
                !question.text.to_lowercase().contains(word),
                "a {:?} has {word}",
                question.kind
            );
        }
    }
    // Each of the other words is asked, as a word of a name or as a code.
    for (word, number) in TYPED.iter().zip(6..) {
        assert!(
            made.iter()
                .any(|q| q.targets == [number] && q.text.eq_ignore_ascii_case(word)),
            "no question with {word}"
        );
    }
    assert!(
        one(&made, QueryKind::Folder, 20)
            .text
            .starts_with("acervo ")
    );
    assert!(of(&made, QueryKind::CodeNumber, 30).is_empty());
    assert!(!of(&made, QueryKind::CodeNumber, 31).is_empty());
    assert!(of(&made, QueryKind::Data, 40).is_empty());
    assert!(one(&made, QueryKind::Data, 41).text.contains("48213"));
    assert!(made.iter().any(|q| q.text.contains('"')));
}

/// A French and a Portuguese file with the same long word, `holders` more
/// families of `tag` with it, and French families without it up to `french`.
fn common_word_files(holders: u32, tag: &str, french: u32) -> Vec<File> {
    let french_sentence =
        "Demain le comité transcontinental examinera la nouvelle passerelle métallique.";
    let portuguese_sentence =
        "Ontem a comissão transcontinental aprovou o grande viaduto rodoviário.";
    let mut files = vec![
        file(1, "a.pdf", "fr", &["Couverture.", french_sentence]),
        file(2, "b.pdf", "pt", &["Capa.", portuguese_sentence]),
        vocabulary(
            3,
            "fr",
            "demain comité examinera nouvelle passerelle métallique",
        ),
        vocabulary(4, "pt", "ontem comissão aprovou grande viaduto rodoviário"),
    ];
    for number in 0..holders {
        files.push(vocabulary(100 + number, tag, "transcontinental"));
    }
    // Files 1 and 3 are French, and the holders when their tag is.
    let so_far = 2 + if tag.starts_with("fr") { holders } else { 0 };
    for number in so_far..french {
        files.push(vocabulary(200 + number, "fr", "remplissage"));
    }
    files
}

// SPEC-0004-R31
#[test]
fn a_common_word_of_the_language_is_no_content_word() {
    let has_it = |files: Vec<File>, kind: QueryKind, number: u32| {
        let made = questions(files);
        words_of(&one(&made, kind, number).text).contains(&"transcontinental")
    };
    let french = |files| has_it(files, QueryKind::OtherLanguages, 1);
    // 5 of 49 French families: more than one in ten. `fr-CA` is French.
    assert!(!french(common_word_files(4, "fr-CA", 49)));
    // It is not common in Portuguese.
    assert!(has_it(
        common_word_files(4, "fr-CA", 49),
        QueryKind::Content,
        2
    ));
    // 5 of 50 is one in ten, and not more.
    assert!(french(common_word_files(4, "fr", 50)));
    // 4 families are too few to say, also when they are all but one of five.
    assert!(french(common_word_files(3, "fr", 5)));
    // Files without a language are a group of their own.
    assert!(french(common_word_files(10, "", 12)));
    // The copies of a family count once.
    let mut copies = common_word_files(8, "fr", 20);
    for file in &mut copies {
        if file.number >= 100 && file.number < 200 {
            file.family = 100;
        }
    }
    assert!(french(copies));
}

#[test]
fn the_order_of_copies_far_apart_changes_nothing() {
    // Four families have the word: too few to make it common. One of them has
    // three copies, which must count once wherever they stand.
    let mut files = common_word_files(5, "fr", 12);
    for file in &mut files {
        if file.number >= 102 && file.number <= 104 {
            file.family = 102;
        }
    }
    let grouped = questions(files.clone());
    assert!(
        words_of(&one(&grouped, QueryKind::OtherLanguages, 1).text).contains(&"transcontinental")
    );
    // The copies with a file of another family between each two of them.
    let at = |number: u32| files.iter().position(|f| f.number == number).unwrap();
    let mut apart = files.clone();
    apart.swap(at(100), at(103));
    apart.swap(at(102), at(1));
    let last = apart.len() - 1;
    apart.swap(at(104), last);
    assert_eq!(grouped, questions(apart));
}

// SPEC-0004-R31
#[test]
fn the_words_of_a_question_come_from_one_place() {
    // In each text the two longest words are in different places.
    let middle = "Hidráulica parada ontem. Vazamento grande hoje.";
    let made = questions(vec![
        file(1, "parecer trator.pdf", "pt", &["Capa.", middle, "Fim."]),
        vocabulary(90, "pt", "hidráulica parada ontem vazamento grande hoje"),
    ]);
    let words = words_of(&one(&made, QueryKind::NameAndDetail, 1).text).join(" ");
    let detail = words_from_the_text(QueryKind::NameAndDetail, &words_of(&words)).unwrap();
    assert!(in_one_place_of("pdf", middle, &detail), "{detail}");

    let long = format!("Hidráulica parada {}vazamento grande.", "xx ".repeat(38));
    for (name, rival, text) in [
        ("a.pdf", "b.docx", "Contrato antigo. Locação recente."),
        // A line of a data file is a place, also with a full stop in it.
        ("a.csv", "b.csv.txt", "contrato,antigo\nlocação,recente,1.5"),
        // The same for a text without sentences.
        ("a.txt", "b.docx", "contrato antigo\nlocação recente"),
        // 40 words are a place; the last two are in the next one.
        ("a.pdf", "b.docx", long.as_str()),
    ] {
        let made = questions(vec![
            file(1, name, "pt", &[text]),
            file(2, rival, "pt", &[text]),
        ]);
        let question = one(&made, QueryKind::TypedFilter, 1);
        let (words, filter) = question.text.rsplit_once(' ').unwrap();
        let extension = filter.strip_prefix("ext:").unwrap();
        assert!(
            in_one_place_of(extension, text, words),
            "{extension}: {words}"
        );
    }

    // A name that says nothing: words of the text after the folder.
    let text = "Hidrante quebrado. Extintores vencidos.";
    let folders = ["Acervo", "Licitações"];
    let made = questions(vec![
        file(1, "2021.pdf", "pt", &[text]).folders(&folders),
        file(2, "edital.pdf", "pt", &["regras"]).folders(&folders),
        vocabulary(90, "pt", "hidrante quebrado extintores vencidos"),
    ]);
    let question = one(&made, QueryKind::Folder, 1);
    let typed = words_of(&question.text);
    assert_eq!(typed.len(), 3);
    assert!(in_one_place_of("pdf", text, &typed[1..].join(" ")));

    // The word beside a phrase in quotes.
    let mut files = Vec::new();
    for number in 0..8 {
        let [a, b, c, d] =
            ["alfa", "beta", "gama", "delta"].map(|word| format!("{word}{}", letters(number)));
        let text = format!("{a} {b}, {c}. {d}extenso.");
        let number = u32::try_from(number).unwrap();
        files.push(file(number, "t.txt", "pt", &[&text]));
        files.push(vocabulary(
            20 + number,
            "pt",
            &format!("{a} {b} {c} {d}extenso"),
        ));
    }
    let made = questions(files.clone());
    let quoted: Vec<_> = made.iter().filter(|q| q.text.contains('"')).collect();
    assert!(!quoted.is_empty());
    for question in quoted {
        assert!(!question.text.contains("extenso"), "{}", question.text);
    }

    // The word beside a code is the nearest one, the one before on a tie. Each
    // code is in two families, so that only the word finds the file.
    let made = questions(vec![
        file(
            1,
            "a.pdf",
            "pt",
            &["Pagamento extraordinario atrasado. Segue nota NF-e 004512 emitida."],
        ),
        file(2, "b.pdf", "pt", &["Recibo NF-e 004512 arquivado."]),
        vocabulary(
            90,
            "pt",
            "pagamento extraordinario atrasado segue nota emitida recibo arquivado",
        ),
    ]);
    let question = one(&made, QueryKind::CodeNumber, 1);
    assert_eq!(question.text.to_lowercase(), "nota nf-e 004512");
}

// SPEC-0004-R31
#[test]
fn a_value_goes_with_the_words_beside_it() {
    let asked = |line: &str| -> String {
        let made = questions(vec![
            file(1, "a.csv", "", &[line]),
            vocabulary(
                90,
                "pt",
                "impermeabilização madeira fornecedor parafusos transportadora",
            ),
        ]);
        one(&made, QueryKind::Data, 1).text.clone()
    };
    // The word before wins a tie, and the longest word is far.
    assert_eq!(
        asked("impermeabilização;madeira;48213;fornecedor"),
        "madeira 48213"
    );
    // The nearest word is after the value.
    assert_eq!(
        asked("impermeabilização;parafusos;de;73105;transportadora"),
        "73105 transportadora"
    );
}

// SPEC-0004-R31
#[test]
fn a_function_words_question_is_a_piece_of_the_sentence() {
    // `sempre` is common here, so it is no content word, and it stays typed.
    let sentence = "Revisar sempre o controle sempre do estoque sempre na auditoria anual.";
    let mut files = vec![
        file(1, "a.pdf", "pt", &["Capa.", sentence]),
        vocabulary(90, "pt", "revisar sempre controle estoque auditoria anual"),
    ];
    files.extend((0..4).map(|number| vocabulary(91 + number, "pt", "sempre")));
    let made = questions(files);
    let question = one(&made, QueryKind::FunctionWords, 1);
    assert!(is_piece_of(sentence, &question.text), "{}", question.text);
    assert!(words_of(&question.text).len() <= 7);

    // A number, or a word that only this file has, fits in no piece. A short
    // word that other files have does, also when it is no function word.
    for (between, fits) in [("4521", 0), ("zumbido", 0), ("foi", 1)] {
        let sentence =
            format!("Vistoriou barragem a {between} principal engenheiro anotou infiltração.");
        let known = "vistoriou barragem principal engenheiro anotou infiltração 4521 foi";
        let made = questions(vec![
            file(1, "a.pdf", "pt", &["Capa.", &sentence]),
            vocabulary(90, "pt", known),
        ]);
        assert_eq!(count_per_kind(&made)[&QueryKind::Content], 1);
        let pieces = count_per_kind(&made)[&QueryKind::FunctionWords];
        assert_eq!(pieces, fits, "{between}");
    }
}

/// Families of a language that each have these words.
fn families_with(first: u32, count: u32, language: &str, words: &str) -> Vec<File> {
    (first..first + count)
        .map(|number| vocabulary(number, language, words))
        .collect()
}

// SPEC-0004-R31
#[test]
fn the_language_of_a_question_is_that_of_its_words() {
    let sentence = "Depois da chuva o engenheiro vistoriou a barragem principal ontem.";
    let mut files = vec![
        // An English file with a Portuguese name.
        file(1, "chamados remoto.pdf", "en", &["Remote tickets."]),
        // Pictures have no language.
        file(2, "pluie torrent.jpg", "", &[]),
        file(3, "20120623.jpg", "", &[]),
        file(4, "wartung pumpe.jpg", "", &[]),
        file(5, "manual revision.jpg", "", &[]),
        // Words of a passage: the language of the file.
        file(6, "a.pdf", "pt", &["Capa.", sentence]),
    ];
    files.extend(families_with(100, 5, "pt", "chamados remoto"));
    files.extend(families_with(200, 5, "en", "remote manual revision"));
    files.extend(families_with(300, 5, "fr", "pluie torrent"));
    // Too few families of German to say.
    files.extend(families_with(400, 4, "de", "wartung pumpe"));
    // More families of Portuguese have the words, but a smaller share.
    files.extend(families_with(500, 6, "pt", "manual revision"));
    files.extend(families_with(600, 30, "pt", "outro"));
    files.extend(families_with(
        700,
        5,
        "es",
        "depois chuva engenheiro vistoriou barragem principal ontem",
    ));
    let made = questions(files);
    let language = |kind, number| one(&made, kind, number).language;
    assert_eq!(language(QueryKind::Name, 1), "pt");
    assert_eq!(language(QueryKind::NoText, 2), "fr");
    // No word of letters, and no language that has it: as for its file, and
    // most files here are Portuguese.
    assert_eq!(language(QueryKind::NoText, 3), "pt");
    assert_eq!(language(QueryKind::NoText, 4), "pt");
    assert_eq!(language(QueryKind::NoText, 5), "en");
    assert_eq!(language(QueryKind::Content, 6), "pt");
}

// SPEC-0004-R31
#[test]
fn one_file_of_a_rare_language_does_not_decide_the_language() {
    // One German family of 5 has one of the words, and 5 English ones of 60
    // have both.
    let mut files = vec![file(1, "august readings.jpg", "", &[])];
    files.push(vocabulary(100, "de", "august"));
    files.extend(families_with(101, 4, "de", "andere"));
    files.extend(families_with(200, 5, "en", "august readings"));
    files.extend(families_with(205, 55, "en", "other"));
    let made = questions(files);
    assert_eq!(one(&made, QueryKind::NoText, 1).language, "en");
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
fn a_file_that_is_left_out_is_in_no_proportion() {
    let files = vec![
        file(1, "a.pdf", "pt", &["texto"]),
        file(2, "main.rs", "", &["fn main() {}"]).left_out(),
    ];
    let found = proportions(&Source(files)).unwrap();
    assert_eq!((found.files, found.passages), (1, 1));
    assert_eq!((found.documents, found.code), (1.0, 0.0));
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
