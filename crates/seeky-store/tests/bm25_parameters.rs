//! WP-4.6 / SPEC-0010-R34: BM25 `k1`/`b` reach the lexical backend with the
//! query, and the as-built default stays byte-identical.
//!
//! The carrier is query-time, not a generation build key: the custom scorer
//! reads FTS5's auxiliary data on a `query_only` reader, so no table, build key,
//! or recipe changes and no rebuild happens for a tuning point.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::TestDir;
use seeky_core::{
    Bm25Parameters, IndexError, LexicalIndex, LexicalQuery, PassageId, Scored, UnitFilter,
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

fn search(
    index: &dyn LexicalIndex,
    bm25: Option<Bm25Parameters>,
) -> Result<Vec<Scored<PassageId>>, IndexError> {
    index.search_with_bm25(
        &LexicalQuery {
            text: "\"renewal\"*".to_string(),
        },
        bm25,
        UnitFilter::All,
        10,
    )
}

// SPEC-0010-R34: absent or as-built parameters keep FTS5's own scorer.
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
    let query = LexicalQuery {
        text: "\"renewal\"*".to_string(),
    };
    let baseline = index.search(&query, UnitFilter::All, 10)?;
    let none = index.search_with_bm25(&query, None, UnitFilter::All, 10)?;
    let explicit = index.search_with_bm25(
        &query,
        Some(Bm25Parameters::FTS5_DEFAULT),
        UnitFilter::All,
        10,
    )?;
    assert_eq!(baseline.len(), none.len());
    for ((baseline, none), explicit) in baseline.iter().zip(&none).zip(&explicit) {
        assert_eq!(baseline.unit, none.unit);
        assert_eq!(baseline.score.to_bits(), none.score.to_bits());
        assert_eq!(none.unit, explicit.unit);
        assert_eq!(none.score.to_bits(), explicit.score.to_bits());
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
    let b_zero = scores(&search(index, Some(Bm25Parameters { k1: 1.2, b: 0.0 }))?);
    let b_one = scores(&search(index, Some(Bm25Parameters { k1: 1.2, b: 1.0 }))?);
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
    let hits = search(index, Some(Bm25Parameters { k1: 0.0, b: 0.75 }))?;
    assert!(!hits.is_empty());
    assert!(
        hits.iter().all(|hit| hit.score.is_finite()),
        "k1 = 0 still yields a finite score"
    );

    let error = search(index, Some(Bm25Parameters { k1: -0.5, b: 0.75 }));
    assert!(matches!(error, Err(IndexError::InvalidBm25Parameters)));
    let error = search(index, Some(Bm25Parameters { k1: 1.2, b: 1.5 }));
    assert!(matches!(error, Err(IndexError::InvalidBm25Parameters)));
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0010-R34: an expression the custom scorer cannot decompose must never
// silently run the stock scorer when an explicit pair was configured. The
// identifier pipeline emits this shape: `("a"* OR "b"*) AND ("id")`.
#[test]
fn non_decomposable_expression_is_typed_not_overridden() -> common::TestResult {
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
        "renewal contract",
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
    let query = LexicalQuery {
        text: "(\"renewal\"* OR \"budget\"*) AND (\"contract\")".to_string(),
    };
    let stock = index.search(&query, UnitFilter::All, 10)?;
    assert!(!stock.is_empty(), "the expression matches the fixture");

    // The as-built pair is the stock path, byte-for-byte.
    let as_built = index.search_with_bm25(
        &query,
        Some(Bm25Parameters::FTS5_DEFAULT),
        UnitFilter::All,
        10,
    )?;
    assert_eq!(as_built.len(), stock.len());
    for (as_built, stock) in as_built.iter().zip(&stock) {
        assert_eq!(as_built.unit, stock.unit);
        assert_eq!(as_built.score.to_bits(), stock.score.to_bits());
    }

    // An explicit non-default pair cannot be honored for this form: typed
    // refusal, never the stock scorer with the configured values replaced.
    let error = index
        .search_with_bm25(
            &query,
            Some(Bm25Parameters { k1: 0.9, b: 0.4 }),
            UnitFilter::All,
            10,
        )
        .expect_err("a non-decomposable expression must be typed");
    assert!(matches!(error, IndexError::InvalidBm25Parameters));
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}
