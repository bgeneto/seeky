//! The full text searches the words of a query (ADR-0109, SPEC-0006-R73, R74).
//! The concepts are built by hand here; `seeky-engine` has the same search from
//! a typed query.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::TestDir;
use seeky_core::{
    Concept, ConceptKind, FileSet, LexicalAnswer, LexicalQuery, PassageId, UnitFilter, WordStart,
};
use seeky_store::Store;

/// One file of one passage for each text.
fn indexed(texts: &[&str]) -> (TestDir, Store) {
    let dir = TestDir::new().expect("dir");
    let store = common::open(&dir).expect("store");
    let docs = dir.join("docs");
    let root = common::add_root(&store, &docs).expect("root");
    for (number, text) in texts.iter().enumerate() {
        let title = format!("{number}.txt");
        common::write_file(&store, &root, &docs.join(&title), &title, text).expect("file");
    }
    (dir, store)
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
