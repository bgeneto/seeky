//! WP-2.7 analyzer variants behind the `LexicalIndex` trait (SPEC-0006-R20 to
//! R23).
//!
//! Each test builds a store whose lexical instance was created with one
//! analyzer: an analyzer is chosen when the generation is created, never per
//! query. The as-built default keeps its table and behavior; every challenger
//! variant is a separate component with its own build key and table.
//!
//! Fixtures are synthetic and per-test (AGENTS section 6), and no test asserts
//! ranking quality: `seeky-bench` owns that.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::TestDir;
use seeky_core::{FileSet, LexicalQuery, ResolvedFilter, UnitFilter, WordStart};
use seeky_store::{LexicalAnalyzer, Store};

/// Four synthetic passages: Portuguese with diacritics, English inflections,
/// a code identifier, and a distractor.
const CORPUS: [(&str, &str, &str); 4] = [
    (
        "relatorio.txt",
        "relatorio",
        "Relatório anual de contas do escritório",
    ),
    (
        "renewal.txt",
        "renewal",
        "The contract renewal terms and renewals",
    ),
    (
        "handler.txt",
        "handler",
        "extraction_pipeline_helper_2_002Sum",
    ),
    ("atlas.txt", "atlas", "Atlas meeting minutes about coffee"),
];

fn trigram() -> LexicalAnalyzer {
    LexicalAnalyzer::Fts5Trigram {
        remove_diacritics: 1,
        case_sensitive: false,
    }
}

fn folded() -> LexicalAnalyzer {
    LexicalAnalyzer::Fts5Unicode61 {
        remove_diacritics: 2,
    }
}

fn sensitive() -> LexicalAnalyzer {
    LexicalAnalyzer::Fts5Unicode61 {
        remove_diacritics: 0,
    }
}

/// A store seeded with [`CORPUS`] under one analyzer.
fn indexed(analyzer: LexicalAnalyzer) -> (TestDir, Store) {
    let dir = TestDir::new().expect("temp dir");
    let store = common::open(&dir).expect("store");
    store
        .ensure_text_generation(common::lexical_recipe(analyzer))
        .expect("generation");
    let root = common::add_root(&store, dir.path()).expect("root");
    for (name, title, content) in CORPUS {
        let path = dir.join(&format!("corpus/{name}"));
        common::write_file(&store, &root, &path, title, content).expect("write");
    }
    (dir, store)
}

/// Passage ids matching the words of `words`, their start searched.
fn ids(store: &Store, words: &str, limit: usize) -> Vec<i64> {
    let snapshot = store.read().expect("snapshot");
    common::lexical_ids(&snapshot, words, limit).expect("search")
}

fn all_files(store: &Store) -> Vec<seeky_core::FileId> {
    store
        .read()
        .expect("snapshot")
        .filter_file_set(&ResolvedFilter::default())
        .expect("files")
        .ids()
        .to_vec()
}

fn lexical_table_sql(dir: &TestDir) -> Vec<String> {
    let connection = common::raw(dir);
    let mut statement = connection
        .prepare(
            "SELECT name, COALESCE(sql, '') FROM sqlite_master
             WHERE sql LIKE 'CREATE VIRTUAL TABLE%' ORDER BY name",
        )
        .expect("prepare");
    statement
        .query_map([], |row| {
            Ok(format!(
                "{}: {}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })
        .expect("query")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("rows")
}

#[test]
fn trigram_variant_matches_substrings_and_reports_its_backend() {
    // SPEC-0006-R20/R23: the challenger sits behind the same trait and serves
    // substring and identifier lookups the whole-word analyzer cannot.
    let (_dir, store) = indexed(trigram());
    let snapshot = store.read().expect("snapshot");
    let index = snapshot.lexical().expect("lexical").expect("backend");
    assert_eq!(index.descriptor().backend, "fts5-trigram");
    assert!(index.descriptor().supports_pushdown);

    let substring = ids(&store, "atorio", 10);
    assert_eq!(substring.len(), 1, "substring of relatório: {substring:?}");
    let identifier = ids(&store, "pipeline", 10);
    assert_eq!(identifier.len(), 1, "identifier substring: {identifier:?}");
    assert_ne!(substring, identifier);

    let (_baseline_dir, baseline) = indexed(folded());
    assert!(
        ids(&baseline, "atorio", 10).is_empty(),
        "the as-built analyzer tokenizes whole words"
    );
    assert_eq!(ids(&baseline, "pipeline", 10).len(), 1);
}

#[test]
fn trigram_variant_ignores_terms_shorter_than_three_characters() {
    // A trigram cannot index or match a 2-character term; the variant reports
    // no hit instead of an FTS5 syntax error.
    let (_dir, store) = indexed(trigram());
    assert!(ids(&store, "de", 10).is_empty());
    assert!(ids(&store, "de xyzzy", 10).is_empty());
    // A surviving term still matches when another is dropped.
    assert_eq!(ids(&store, "de atlas", 10).len(), 1);
    // No word, or only punctuation, is an empty result.
    assert!(ids(&store, "", 10).is_empty());
    assert!(ids(&store, "\"", 10).is_empty());
    assert!(ids(&store, "\"\"\"\"", 10).is_empty());
}

#[test]
fn trigram_variant_pushes_the_file_filter_down() {
    // SPEC-0006-R22: the hits are the top limit among allowed files only.
    let (_dir, store) = indexed(trigram());
    let snapshot = store.read().expect("snapshot");
    let files = all_files(&store);
    let hit = ids(&store, "relatorio", 10);
    assert_eq!(hit.len(), 1);
    let owner = files
        .iter()
        .position(|&file| {
            common::first_passage(&snapshot, file)
                .expect("first passage")
                .map(|passage| passage.0)
                == Some(hit[0])
        })
        .expect("owning file");

    let index = snapshot.lexical().expect("lexical").expect("backend");
    let query = LexicalQuery::of_words("relatorio", WordStart::Typing);
    let allowed = FileSet::new(vec![files[owner]]);
    let pushed = index
        .search(&query, UnitFilter::Files(&allowed), 5)
        .expect("search")
        .passages;
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].unit.0, hit[0]);

    let without_owner = FileSet::new(
        files
            .iter()
            .enumerate()
            .filter(|(position, _)| *position != owner)
            .map(|(_, file)| *file)
            .collect(),
    );
    assert!(
        index
            .search(&query, UnitFilter::Files(&without_owner), 5)
            .expect("search")
            .passages
            .is_empty()
    );
    assert!(
        index
            .search(&query, UnitFilter::Files(&FileSet::new(Vec::new())), 5)
            .expect("search")
            .passages
            .is_empty()
    );
}

#[test]
fn porter_analyzer_stems_english_inflections() {
    // The English stemming ablation: a query in one inflection matches the
    // passage that carries another. The as-built analyzer does not.
    let porter = LexicalAnalyzer::Fts5Porter;
    let (_dir, store) = indexed(porter);
    let stemmed = ids(&store, "renewing", 10);
    assert_eq!(
        stemmed.len(),
        1,
        "porter folds renewal/renewing: {stemmed:?}"
    );

    let (_plain_dir, plain) = indexed(folded());
    assert!(
        ids(&plain, "renewing", 10).is_empty(),
        "unicode61 keeps inflections distinct"
    );
    assert_eq!(ids(&plain, "renewal", 10).len(), 1);
}

#[test]
fn diacritic_folding_is_an_ablation_with_observable_behavior() {
    // remove_diacritics 2 folds the unaccented query onto the accented text;
    // remove_diacritics 0 keeps them apart, in both directions.
    let (_folded_dir, folded_store) = indexed(folded());
    assert_eq!(ids(&folded_store, "relatorio", 10).len(), 1);
    assert_eq!(ids(&folded_store, "relatório", 10).len(), 1);

    let (_sensitive_dir, sensitive_store) = indexed(sensitive());
    assert!(ids(&sensitive_store, "relatorio", 10).is_empty());
    assert_eq!(ids(&sensitive_store, "relatório", 10).len(), 1);
}

#[test]
fn the_default_analyzer_keeps_the_as_built_table() {
    // SPEC-0006-R23: the as-built DDL and build key are unchanged.
    let dir = TestDir::new().expect("temp dir");
    let store = common::open(&dir).expect("store");
    let snapshot = store.read().expect("snapshot");
    let index = snapshot.lexical().expect("lexical").expect("backend");
    assert_eq!(index.descriptor().backend, "fts5");
    let default_key = index.descriptor().build_key.clone();
    drop(snapshot);

    let tables = lexical_table_sql(&dir);
    assert_eq!(tables.len(), 1, "{tables:?}");
    assert!(
        tables[0].contains("tokenize='unicode61 remove_diacritics 2'"),
        "{tables:?}"
    );

    // Another analyzer is a different component, not a rerun of this one.
    let trigram_dir = TestDir::new().expect("temp dir");
    let trigram_store = common::open(&trigram_dir).expect("store");
    trigram_store
        .ensure_text_generation(common::lexical_recipe(trigram()))
        .expect("generation");
    let snapshot = trigram_store.read().expect("snapshot");
    let index = snapshot.lexical().expect("lexical").expect("backend");
    assert_eq!(index.descriptor().backend, "fts5-trigram");
    assert_ne!(index.descriptor().build_key, default_key);
    drop(snapshot);
    let tables = lexical_table_sql(&trigram_dir);
    assert!(
        tables
            .iter()
            .any(|sql| sql.contains("tokenize='trigram remove_diacritics 1'")),
        "{tables:?}"
    );
    assert!(
        tables
            .iter()
            .any(|sql| sql.contains("tokenize='unicode61 remove_diacritics 2'")),
        "the bootstrap instance keeps its table: {tables:?}"
    );
}

#[test]
fn malformed_queries_never_panic() {
    // AGENTS section 6: hostile input yields a typed error or an empty result.
    let long = "a".repeat(4096);
    for analyzer in [trigram(), folded()] {
        let (_dir, store) = indexed(analyzer);
        let snapshot = store.read().expect("snapshot");
        let index = snapshot.lexical().expect("lexical").expect("backend");
        for words in [
            "\"unbalanced",
            "(",
            ")",
            "*",
            "\u{0}",
            "\"nul\u{0}inside\"*",
            long.as_str(),
            "\"a\"* AND (\"b\"* OR",
            "NEAR(\"a\" \"b\")",
        ] {
            for start in [WordStart::Typing, WordStart::WhenAlone] {
                let query = LexicalQuery::of_words(words, start);
                let result = index.search(&query, UnitFilter::All, 10);
                assert!(result.is_ok(), "unexpected error for {words:?}: {result:?}");
            }
        }
    }
}

#[test]
fn an_unreadable_recipe_is_a_typed_error_not_a_default() {
    // Guessing the analyzer would serve a table built with another tokenizer.
    let dir = TestDir::new().expect("temp dir");
    let store = common::open(&dir).expect("store");
    store
        .ensure_text_generation(common::lexical_recipe(trigram()))
        .expect("generation");
    drop(store);
    let connection = common::raw(&dir);
    connection
        .execute(
            "UPDATE generations SET recipe = '{\"format\":1}' WHERE state = 'active'",
            [],
        )
        .expect("corrupt recipe");
    drop(connection);
    // Opening reads the published generation and refuses a recipe it cannot
    // resolve, rather than serving a table built with another analyzer.
    assert!(
        Store::open(common::config(&dir), common::disk()).is_err(),
        "a broken recipe must not fall back to the default analyzer"
    );
}
