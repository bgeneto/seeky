//! WP-4.6 / SPEC-0010-R34: BM25 `k1`/`b` reach the lexical backend with the
//! query, and the default pair scores like FTS5's `bm25()`.
//!
//! The carrier is query-time, not a generation build key: the one scorer
//! (SPEC-0006-R73) runs inside FTS5 on a `query_only` reader, so no table,
//! build key, or recipe changes and no rebuild happens for a tuning point.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::TestDir;
use seeky_core::{
    Bm25Parameters, ConceptKind, IndexError, LexicalIndex, LexicalQuery, PassageId, Scored,
    UnitFilter, WordStart,
};
use seeky_store::Store;
use std::collections::HashMap;

const FILLER: &str = "the annual report covers local search and the budget of the company";

fn passage_of(store: &Store, root: &str, path: &std::path::Path) -> i64 {
    let snapshot = store.read().expect("snapshot");
    let file = snapshot
        .file_ids_under_path(root, path)
        .expect("file ids")
        .into_iter()
        .next()
        .expect("a file row");
    snapshot
        .passages_for_file(file)
        .expect("passages")
        .first()
        .expect("a passage")
        .id
}

fn scores(hits: &[Scored<PassageId>]) -> HashMap<i64, f32> {
    hits.iter().map(|hit| (hit.unit.0, hit.score)).collect()
}

fn renewal(bm25: Bm25Parameters) -> LexicalQuery {
    let mut query = LexicalQuery::of_words("renewal", WordStart::Never);
    query.bm25 = bm25;
    query
}

fn search(
    index: &dyn LexicalIndex,
    bm25: Bm25Parameters,
) -> Result<Vec<Scored<PassageId>>, IndexError> {
    Ok(index.search(&renewal(bm25), UnitFilter::All, 10)?.passages)
}

// SPEC-0010-R34: the default pair gives the order and the scores of FTS5's own
// `bm25()`.
#[test]
fn as_built_default_is_byte_identical() -> common::TestResult {
    let test_dir = TestDir::new()?;
    let store = common::open(&test_dir)?;
    store.ensure_text_generation(common::lexical_recipe(
        seeky_store::LexicalAnalyzer::DEFAULT,
    ))?;
    let root = common::add_root(&store, test_dir.path())?;
    common::write_file(
        &store,
        &root,
        &test_dir.join("corpus/short.txt"),
        "short",
        "renewal renewal",
    )?;
    common::write_file(
        &store,
        &root,
        &test_dir.join("corpus/long.txt"),
        "long",
        &format!("{FILLER} renewal renewal"),
    )?;

    let snapshot = store.read()?;
    let index = snapshot.lexical()?.expect("a lexical index");
    let hits = search(index, Bm25Parameters::FTS5_DEFAULT)?;
    assert_eq!(hits.len(), 2);

    let raw = common::raw(&test_dir);
    let table: String = raw.query_row(
        "SELECT name FROM sqlite_master WHERE sql LIKE 'CREATE VIRTUAL TABLE%'
         AND name LIKE 'lexical_fts_%' ORDER BY name DESC LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    let stock: Vec<(i64, f64)> = raw
        .prepare(&format!(
            "SELECT rowid, -bm25({table}) AS score FROM {table}
             WHERE {table} MATCH '\"renewal\"' ORDER BY score DESC, rowid"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(stock.len(), hits.len());
    for (hit, (id, score)) in hits.iter().zip(stock) {
        assert_eq!(hit.unit.0, id);
        assert!(
            (f64::from(hit.score) - score).abs() <= 1e-6 * score.abs().max(1e-6),
            "{} against {score}",
            hit.score
        );
    }
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0010-R34: a non-default b changes the ranking; b = 0 ignores document
// length while b = 1 penalizes the longer passage.
#[test]
fn b_changes_the_length_normalization() -> common::TestResult {
    let test_dir = TestDir::new()?;
    let store = common::open(&test_dir)?;
    store.ensure_text_generation(common::lexical_recipe(
        seeky_store::LexicalAnalyzer::DEFAULT,
    ))?;
    let root = common::add_root(&store, test_dir.path())?;
    let short_path = test_dir.join("corpus/short.txt");
    common::write_file(&store, &root, &short_path, "short", "renewal renewal")?;
    let long_path = test_dir.join("corpus/long.txt");
    common::write_file(
        &store,
        &root,
        &long_path,
        "long",
        &format!("{FILLER} renewal renewal"),
    )?;
    let short = passage_of(&store, &root, &short_path);
    let long = passage_of(&store, &root, &long_path);

    let snapshot = store.read()?;
    let index = snapshot.lexical()?.expect("a lexical index");
    let b_zero = scores(&search(index, Bm25Parameters { k1: 1.2, b: 0.0 })?);
    let b_one = scores(&search(index, Bm25Parameters { k1: 1.2, b: 1.0 })?);
    let short_zero = b_zero[&short];
    let long_zero = b_zero[&long];
    assert!(
        (short_zero - long_zero).abs() < 1e-6,
        "b = 0 ignores the length: short={short_zero} long={long_zero}"
    );
    assert!(
        b_one[&short] > b_one[&long],
        "b = 1 prefers the shorter passage: short={} long={}",
        b_one[&short],
        b_one[&long]
    );
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0010-R34: k1 = 0 removes saturation; a bad pair is a typed error, never a
// silent clamp.
#[test]
fn k1_zero_and_invalid_parameters_are_typed() -> common::TestResult {
    let test_dir = TestDir::new()?;
    let store = common::open(&test_dir)?;
    store.ensure_text_generation(common::lexical_recipe(
        seeky_store::LexicalAnalyzer::DEFAULT,
    ))?;
    let root = common::add_root(&store, test_dir.path())?;
    common::write_file(
        &store,
        &root,
        &test_dir.join("corpus/renewal.txt"),
        "renewal",
        "renewal renewal renewal",
    )?;

    let snapshot = store.read()?;
    let index = snapshot.lexical()?.expect("a lexical index");
    let hits = search(index, Bm25Parameters { k1: 0.0, b: 0.75 })?;
    assert!(!hits.is_empty());
    assert!(
        hits.iter().all(|hit| hit.score.is_finite()),
        "k1 = 0 still yields a finite score"
    );

    let error = search(index, Bm25Parameters { k1: -0.5, b: 0.75 });
    assert!(matches!(error, Err(IndexError::InvalidBm25Parameters)));
    let error = search(index, Bm25Parameters { k1: 1.2, b: 1.5 });
    assert!(matches!(error, Err(IndexError::InvalidBm25Parameters)));
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0010-R34: there is one scorer, so a query with a code takes the
// configured pair like every other query.
#[test]
fn a_query_with_a_code_takes_the_configured_pair() -> common::TestResult {
    let test_dir = TestDir::new()?;
    let store = common::open(&test_dir)?;
    store.ensure_text_generation(common::lexical_recipe(
        seeky_store::LexicalAnalyzer::DEFAULT,
    ))?;
    let root = common::add_root(&store, test_dir.path())?;
    common::write_file(
        &store,
        &root,
        &test_dir.join("corpus/renewal.txt"),
        "renewal",
        "renewal contract inv2024",
    )?;
    common::write_file(
        &store,
        &root,
        &test_dir.join("corpus/budget.txt"),
        "budget",
        "budget contract",
    )?;

    let snapshot = store.read()?;
    let index = snapshot.lexical()?.expect("a lexical index");
    let mut query = LexicalQuery::of_words("inv2024 renewal", WordStart::Never);
    query.concepts[0].kind = ConceptKind::Code;
    let stock = index.search(&query, UnitFilter::All, 10)?.passages;
    query.bm25 = Bm25Parameters { k1: 0.9, b: 0.4 };
    let tuned = index.search(&query, UnitFilter::All, 10)?.passages;
    assert_eq!(stock.len(), 1);
    assert_eq!(tuned.len(), 1);
    assert_ne!(stock[0].score.to_bits(), tuned[0].score.to_bits());
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}
