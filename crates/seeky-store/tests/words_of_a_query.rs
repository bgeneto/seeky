//! The full text searches the words of a query (ADR-0109, SPEC-0006-R73, R74).
//! The concepts are built by hand here; `seeky-engine` has the same search from
//! a typed query.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::TestDir;
use seeky_core::{
    BooleanExpr, Concept, ConceptKind, FileId, FileSet, LexicalAnswer, LexicalQuery, PassageId,
    TextCounts, UnitFilter, WordStart,
};
use seeky_store::{ReadSnapshot, Store, TestHooks, WriteCommand};

/// One file of one passage for each text.
fn indexed(texts: &[&str]) -> (TestDir, Store) {
    indexed_with(texts, TestHooks::default())
}

fn indexed_with(texts: &[&str], hooks: TestHooks) -> (TestDir, Store) {
    let dir = TestDir::new().expect("dir");
    let store = common::open_with(&dir, hooks).expect("store");
    let docs = dir.join("docs");
    let root = common::add_root(&store, &docs).expect("root");
    for (number, text) in texts.iter().enumerate() {
        let title = format!("{number}.txt");
        common::write_file(&store, &root, &docs.join(&title), &title, text).expect("file");
    }
    (dir, store)
}

/// The root that [`indexed`] added.
fn root_of(store: &Store, dir: &TestDir) -> String {
    let snapshot = store.read().expect("snapshot");
    let docs = dir.join("docs");
    let root = snapshot.get_root_by_path(&docs.to_string_lossy());
    root.expect("lookup").expect("root").id
}

/// The first passage and the file of the text `number` of [`indexed`].
fn unit_of(store: &Store, dir: &TestDir, number: usize) -> (PassageId, FileId) {
    let root = root_of(store, dir);
    let snapshot = store.read().expect("snapshot");
    let file = snapshot
        .file_id_by_rel_path(&root, &format!("{number}.txt"))
        .expect("lookup")
        .expect("file");
    let passage = common::first_passage(&snapshot, file)
        .expect("passages")
        .expect("a passage");
    (passage, file)
}

/// What the evidence of `answer` says of one passage and one file, read
/// through `reader`.
fn counts_of(
    reader: &ReadSnapshot,
    answer: &LexicalAnswer,
    unit: (PassageId, FileId),
) -> TextCounts {
    let evidence = answer.evidence.as_ref().expect("evidence");
    evidence
        .counts(&[unit.0], &[unit.1], reader)
        .expect("counts")
}

fn concept(forms: &[&str], start: WordStart) -> Concept {
    Concept {
        word: forms[0].to_string(),
        forms: forms.iter().copied().map(String::from).collect(),
        kind: ConceptKind::Word,
        start,
    }
}

fn asked(concepts: Vec<Concept>) -> LexicalQuery {
    let mut query = LexicalQuery::of_words("", WordStart::Never);
    query.concepts = concepts;
    query
}

fn search(store: &Store, query: &LexicalQuery, filter: UnitFilter<'_>) -> LexicalAnswer {
    let snapshot = store.read().expect("snapshot");
    let index = snapshot.lexical().expect("lexical").expect("backend");
    index.search(query, filter, 10).expect("search")
}

/// The texts of the passages of `answer`, sorted.
fn texts(store: &Store, answer: &LexicalAnswer) -> Vec<String> {
    let ids: Vec<PassageId> = answer.passages.iter().map(|hit| hit.unit).collect();
    let snapshot = store.read().expect("snapshot");
    let mut texts: Vec<String> = snapshot
        .hydrate_passages(&ids)
        .expect("passages")
        .units
        .into_iter()
        .map(|passage| passage.text)
        .collect();
    texts.sort();
    texts
}

// SPEC-0006-R74, SPEC-0010-R82
#[test]
fn the_answer_says_which_words_were_searched_by_their_start() {
    let (_dir, store) = indexed(&[
        "contrato de aluguel",
        "contratos vencidos",
        "garantia estendida",
    ]);
    let query = asked(vec![
        // The index has the word and another form of it.
        concept(&["contrato", "contratos"], WordStart::WhenAlone),
        // It does not have the word.
        concept(&["garant", "garants"], WordStart::WhenAlone),
        // It has the word and no other form.
        concept(&["aluguel", "alugueis"], WordStart::WhenAlone),
        concept(&["venc"], WordStart::Never),
        concept(&["estendida"], WordStart::Typing),
    ]);

    let answer = search(&store, &query, UnitFilter::All);
    assert_eq!(answer.by_start, [false, true, true, false, true]);
    assert_eq!(
        texts(&store, &answer),
        [
            "contrato de aluguel",
            "contratos vencidos",
            "garantia estendida"
        ]
    );

    // The instance is asked, not the filter: with no `contratos` among the
    // allowed passages the word still has another form.
    let first = search(
        &store,
        &asked(vec![concept(&["aluguel"], WordStart::Never)]),
        UnitFilter::All,
    );
    let snapshot = store.read().expect("snapshot");
    let file = snapshot
        .hydrate_passages(&[first.passages[0].unit])
        .expect("passage")
        .units[0]
        .file_id;
    let allowed = FileSet::new(vec![file]);
    let narrowed = search(&store, &query, UnitFilter::Files(&allowed));
    assert_eq!(narrowed.by_start, answer.by_start);
    assert_eq!(texts(&store, &narrowed), ["contrato de aluguel"]);
}

// SPEC-0006-R73
#[test]
fn a_filter_does_not_change_the_score_of_a_passage() {
    let (_dir, store) = indexed(&[
        "contrato de venda",
        "contrato contrato de aluguel com outros termos",
        "venda de um carro",
        "recibo",
    ]);
    let query = asked(vec![
        concept(&["contrato", "contratos"], WordStart::WhenAlone),
        concept(&["venda", "vendas"], WordStart::WhenAlone),
    ]);
    let all = search(&store, &query, UnitFilter::All);
    assert_eq!(all.passages.len(), 3);
    let snapshot = store.read().expect("snapshot");
    for hit in &all.passages {
        let file = snapshot
            .hydrate_passages(&[hit.unit])
            .expect("passage")
            .units[0]
            .file_id;
        let allowed = FileSet::new(vec![file]);
        let alone = search(&store, &query, UnitFilter::Files(&allowed));
        assert_eq!(alone.passages.len(), 1);
        assert_eq!(alone.passages[0].unit, hit.unit);
        assert_eq!(alone.passages[0].score.to_bits(), hit.score.to_bits());
    }
}

// SPEC-0006-R76: the counts follow the search, word by word.
#[test]
fn the_counts_follow_how_each_word_was_searched() {
    // `relatorio` is in six of ten passages, so SPEC-0010-R63 leaves it out.
    let mut texts = vec![
        "relatorio garantia peça XT-6578 e xt6578",
        "garantias sobre a XT 6578",
    ];
    texts.extend(["relatorio"; 5]);
    texts.extend(["outro"; 3]);
    let hooks = TestHooks {
        high_df_ratio: Some(0.50),
        high_df_min_passages: Some(5),
        ..TestHooks::default()
    };
    let (dir, store) = indexed_with(&texts, hooks);
    let mut code = concept(&["xt 6578", "xt6578"], WordStart::Never);
    code.kind = ConceptKind::Code;
    let mut query = asked(vec![
        concept(&["relatorio", "relatorios"], WordStart::WhenAlone),
        // No passage has it as a whole word.
        concept(&["garant", "garants"], WordStart::WhenAlone),
        code,
        concept(&["zulu"], WordStart::Never),
    ]);
    query.function_words = vec!["sobre".into()];

    let answer = search(&store, &query, UnitFilter::All);
    let snapshot = store.read().expect("snapshot");
    let first = counts_of(&snapshot, &answer, unit_of(&store, &dir, 0));
    assert_eq!(first.passages, 10);
    assert_eq!(first.with, [None, Some(2), Some(2), Some(0)]);
    // A code counts once for the row of its parts, and once more joined.
    assert_eq!(first.in_passages, [0, 1, 2, 0]);
    assert_eq!(first.in_files, [0, 1, 2, 0]);
    assert_eq!(first.file_passages, [1]);
    // A function word is no concept and has no count.
    let second = counts_of(&snapshot, &answer, unit_of(&store, &dir, 1));
    assert_eq!(second.in_passages, [0, 1, 1, 0]);
}

// SPEC-0006-R76: a commit after the search changes nothing of what the
// evidence says to the snapshot of the search.
#[test]
fn the_evidence_stays_with_the_snapshot_of_its_search() {
    let (dir, store) = indexed(&["contrato de aluguel", "recibo"]);
    let query = asked(vec![concept(&["contrato"], WordStart::Never)]);
    let snapshot = store.read().expect("snapshot");
    let index = snapshot.lexical().expect("lexical").expect("backend");
    let answer = index.search(&query, UnitFilter::All, 10).expect("search");
    let unit = unit_of(&store, &dir, 0);
    let before = counts_of(&snapshot, &answer, unit);
    assert_eq!(
        (before.passages, before.with.as_slice()),
        (2, &[Some(1)][..])
    );

    let docs = dir.join("docs");
    let root = root_of(&store, &dir);
    common::write_file(&store, &root, &docs.join("2.txt"), "2.txt", "contrato novo").expect("file");

    assert_eq!(counts_of(&snapshot, &answer, unit), before);
    let added = counts_of(&snapshot, &answer, unit_of(&store, &dir, 2));
    assert_eq!(added.tokens, [None]);
    assert_eq!(added.file_passages, [0]);
    assert_eq!(added.passages, 2);
}

// SPEC-0002-R31, SPEC-0006-R76: the evidence holds no read of the store. A
// later read keeps the counts of the search, and takes the files as it finds
// them: a file that is gone counts nothing.
#[test]
fn a_later_read_of_the_evidence_takes_the_files_as_they_are() {
    let (dir, store) = indexed(&["contrato de aluguel", "recibo"]);
    let query = asked(vec![concept(&["contrato"], WordStart::Never)]);
    let answer = search(&store, &query, UnitFilter::All);
    assert_eq!(store.open_snapshots(), 0);
    let unit = unit_of(&store, &dir, 0);
    let before = counts_of(&store.read().expect("snapshot"), &answer, unit);
    assert_eq!(before.file_passages, [1]);
    assert_eq!(before.in_files, [1]);

    store
        .writer()
        .submit(WriteCommand::DeleteFile(unit.1))
        .expect("delete")
        .wait()
        .expect("delete");

    let snapshot = store.read().expect("snapshot");
    let after = counts_of(&snapshot, &answer, unit);
    assert_eq!(
        (
            after.passages,
            &after.with,
            &after.tokens,
            &after.in_passages
        ),
        (
            before.passages,
            &before.with,
            &before.tokens,
            &before.in_passages
        )
    );
    assert_eq!(after.file_passages, [0]);
    assert_eq!(after.in_files, [0]);
    let evidence = answer.evidence.expect("evidence");
    let words = evidence.word_passages(&[unit.1], &snapshot).expect("words");
    assert_eq!(words, []);
}

fn term(word: &str) -> BooleanExpr {
    BooleanExpr::Term { term: word.into() }
}

fn phrase(words: &[&str]) -> BooleanExpr {
    BooleanExpr::Phrase {
        terms: words.iter().copied().map(String::from).collect(),
    }
}

/// The numbers of the first `count` texts of [`indexed`] whose file a strict
/// query accepts.
fn accepted(store: &Store, dir: &TestDir, expr: &BooleanExpr, count: usize) -> Vec<usize> {
    let snapshot = store.read().expect("snapshot");
    let index = snapshot.lexical().expect("lexical").expect("backend");
    let files = index
        .matching_files(expr, UnitFilter::All)
        .expect("match")
        .expect("an exact set");
    (0..count)
        .filter(|&number| files.contains(unit_of(store, dir, number).1))
        .collect()
}

// SPEC-0010-R61, R79, SPEC-0006-R45: FTS5 keeps letters that the analyzer
// writes out, so a strict word and a quote are asked in either spelling.
#[test]
fn a_strict_query_reads_a_letter_that_the_analyzer_writes_out_in_either_spelling() {
    let texts = [
        "die lange Stra\u{df}e",
        "die lange Strasse",
        "eine Stra\u{df}e, lange gesperrt",
        "lange Wege",
        "\u{d8}re og \u{141}\u{f3}d\u{17a}",
        "ore og lodz",
        "\u{f8}re og lodz",
        "\u{110}uro und Duro",
        "Duro allein",
    ];
    let (dir, store) = indexed(&texts);
    let accepted = |expr: &BooleanExpr| accepted(&store, &dir, expr, texts.len());

    assert_eq!(accepted(&term("Stra\u{df}e")), [0, 1, 2]);
    assert_eq!(accepted(&term("\u{110}uro")), [7, 8]);
    // As in a search without operators, only the letter as typed adds a
    // spelling.
    assert_eq!(accepted(&term("strasse")), [1]);

    assert_eq!(accepted(&phrase(&["lange", "Stra\u{df}e"])), [0, 1]);
    // Each word of a quote has its own spelling.
    assert_eq!(
        accepted(&phrase(&["\u{d8}re", "og", "\u{141}\u{f3}d\u{17a}"])),
        [4, 5, 6]
    );

    let without = BooleanExpr::And {
        children: vec![
            term("lange"),
            BooleanExpr::Not {
                inner: Box::new(term("Stra\u{df}e")),
            },
        ],
    };
    assert_eq!(accepted(&without), [3]);
}

// SPEC-0006-R45: a name writes these letters out on both sides.
#[test]
fn a_strict_word_finds_a_name_in_either_spelling() {
    let (dir, store) = indexed(&["nichts"]);
    let root = root_of(&store, &dir);
    for title in ["Stra\u{df}e.md", "strasse.log"] {
        let path = dir.join("docs").join(title);
        common::write_file(&store, &root, &path, title, "leer").expect("file");
    }
    let snapshot = store.read().expect("snapshot");
    let index = snapshot.lexical().expect("lexical").expect("backend");
    let files = index
        .matching_files(&term("Stra\u{df}e"), UnitFilter::All)
        .expect("match")
        .expect("an exact set");
    assert_eq!(files.len(), 2);
}

// SPEC-0006-R45: the mixtures of spellings double with each word, so a long
// quote is asked only as typed and as written out.
#[test]
fn a_long_quote_is_found_as_typed_and_written_out() {
    let typed = ["Stra\u{df}e"; 40].join(" ");
    let written_out = ["strasse"; 40].join(" ");
    let (dir, store) = indexed(&[&typed, &written_out, "Stra\u{df}e"]);
    let quote = phrase(&["Stra\u{df}e"; 40]);
    assert_eq!(accepted(&store, &dir, &quote, 3), [0, 1]);
}
