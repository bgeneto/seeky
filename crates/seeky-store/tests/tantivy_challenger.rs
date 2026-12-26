//! The WP-2.7 Tantivy challenger through the SPEC-0006 section 4.4 traits.
//!
//! Runs only with `--features lexical-challenger`: the backend is off by
//! default and no default path may depend on it. The fixtures are synthetic and
//! per-test; ranking quality is `seeky-bench`'s job, not these tests'.
#![cfg(feature = "lexical-challenger")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::{
    Bm25Parameters, ChangeSeq, FileId, FileSet, IndexError, IndexKind, LexicalIndex,
    LexicalIndexWriter, LexicalQuery, PassageChange, PassageId, Scored, UnitFilter, WordStart,
};
use seeky_store::{AnalyzerLanguage, LexicalAnalyzer, TantivyLexicalBuilder, TantivyLexicalIndex};
use std::path::PathBuf;

/// English stemmer plus stopwords: the analyzer the Tantivy side exists for.
fn english() -> LexicalAnalyzer {
    LexicalAnalyzer::Tantivy {
        language: AnalyzerLanguage::En,
        stemming: true,
        stopwords: true,
    }
}

fn portuguese() -> LexicalAnalyzer {
    LexicalAnalyzer::Tantivy {
        language: AnalyzerLanguage::Pt,
        stemming: true,
        stopwords: true,
    }
}

/// A per-test temporary directory.
struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(
            tempfile::Builder::new()
                .prefix("seeky-tantivy-")
                .tempdir()
                .expect("temp dir"),
        )
    }

    fn index(&self) -> PathBuf {
        self.0.path().join("index")
    }
}

const PASSAGES: [(i64, i64, &str); 4] = [
    (1, 1, "The annual budget covers local search"),
    (2, 2, "Contract renewal terms for the year"),
    (3, 3, "Relatório anual de contas do escritório"),
    (4, 4, "Atlas meeting minutes about coffee"),
];

fn populate(dir: &Dir, analyzer: LexicalAnalyzer) -> TantivyLexicalBuilder {
    let mut builder = TantivyLexicalBuilder::open(&dir.index(), analyzer).expect("builder");
    let changes: Vec<PassageChange<'_>> = PASSAGES
        .iter()
        .map(|(id, file, text)| PassageChange::Upsert {
            id: PassageId(*id),
            file: FileId(*file),
            text,
        })
        .collect();
    builder.apply(&changes).expect("apply");
    builder.commit(ChangeSeq(1)).expect("commit");
    builder
}

fn open(dir: &Dir, analyzer: LexicalAnalyzer) -> TantivyLexicalIndex {
    TantivyLexicalIndex::open(&dir.index(), analyzer, "test-tantivy").expect("index")
}

fn words(words: &str) -> LexicalQuery {
    LexicalQuery::of_words(words, WordStart::Never)
}

/// The passages of an answer; Tantivy searches no start of a word.
fn passages(
    index: &TantivyLexicalIndex,
    query: &LexicalQuery,
    filter: UnitFilter<'_>,
    limit: usize,
) -> Vec<Scored<PassageId>> {
    let answer = index.search(query, filter, limit).expect("search");
    assert_eq!(answer.by_start, vec![false; query.concepts.len()]);
    answer.passages
}

fn assert_contract(hits: &[Scored<PassageId>], limit: usize) {
    assert!(hits.len() <= limit, "over limit: {hits:?}");
    for hit in hits {
        assert!(hit.score.is_finite(), "non-finite score: {hits:?}");
    }
    for pair in hits.windows(2) {
        let order = pair[1]
            .score
            .total_cmp(&pair[0].score)
            .then_with(|| pair[0].unit.cmp(&pair[1].unit));
        assert!(
            order != std::cmp::Ordering::Greater,
            "not score desc then id asc: {hits:?}"
        );
    }
}

#[test]
fn tantivy_backend_obeys_r21() {
    // SPEC-0006-R21: bounded, finite, ordered, deterministic, live units only.
    let dir = Dir::new();
    let _builder = populate(&dir, english());
    let index = open(&dir, english());
    assert_eq!(index.descriptor().kind, IndexKind::Lexical);
    assert_eq!(index.descriptor().backend, "tantivy");
    assert!(index.descriptor().supports_pushdown);

    let query = words("the");
    // Stopwords are removed by the analyzer, so this query constrains nothing.
    let hits = passages(&index, &query, UnitFilter::All, 10);
    assert!(hits.is_empty(), "a stopword-only query returns nothing");

    let query = words("annual renewal");
    let hits = passages(&index, &query, UnitFilter::All, 1);
    assert_contract(&hits, 1);
    assert_eq!(hits.len(), 1);
    assert_eq!(
        hits,
        passages(&index, &query, UnitFilter::All, 1),
        "identical input and snapshot must agree"
    );
    assert!(passages(&index, &query, UnitFilter::All, 0).is_empty());
    assert_eq!(passages(&index, &query, UnitFilter::All, 10).len(), 2);
}

#[test]
fn tantivy_backend_pushes_down_top_k_of_allowed_units() {
    // SPEC-0006-R22: the allowed-file set is applied inside the search.
    let dir = Dir::new();
    let _builder = populate(&dir, english());
    let index = open(&dir, english());
    let query = words("annual renewal atlas");
    let all = passages(&index, &query, UnitFilter::All, 10);
    assert_eq!(all.len(), 3);
    let allowed = FileSet::new(vec![FileId(2), FileId(4)]);
    let pushed = passages(&index, &query, UnitFilter::Files(&allowed), 10);
    let expected: Vec<Scored<PassageId>> = all
        .iter()
        .copied()
        .filter(|hit| hit.unit == PassageId(2) || hit.unit == PassageId(4))
        .collect();
    assert_eq!(pushed, expected);
    let empty = FileSet::new(Vec::new());
    assert!(passages(&index, &query, UnitFilter::Files(&empty), 10).is_empty());
}

#[test]
fn upsert_replaces_a_passage_and_delete_removes_it() {
    // Writer contract: apply is visible only after commit and reload (R17).
    let dir = Dir::new();
    let mut builder = populate(&dir, english());
    let index = open(&dir, english());
    index.reload().expect("reload");
    let query = words("budget");
    assert_eq!(passages(&index, &query, UnitFilter::All, 5).len(), 1);

    let update = [PassageChange::Upsert {
        id: PassageId(1),
        file: FileId(1),
        text: "The annual budget now covers remote search",
    }];
    builder.apply(&update).expect("apply");
    // Not committed yet: the reader still serves the previous commit.
    assert_eq!(passages(&index, &query, UnitFilter::All, 5).len(), 1);
    builder.commit(ChangeSeq(2)).expect("commit");
    index.reload().expect("reload");
    let remote = words("remote");
    assert_eq!(
        passages(&index, &remote, UnitFilter::All, 5),
        vec![Scored {
            unit: PassageId(1),
            score: passages(&index, &remote, UnitFilter::All, 5)[0].score,
        }]
    );

    let delete = [PassageChange::Delete { id: PassageId(1) }];
    builder.apply(&delete).expect("apply");
    builder.commit(ChangeSeq(3)).expect("commit");
    index.reload().expect("reload");
    assert!(passages(&index, &remote, UnitFilter::All, 5).is_empty());
    assert_eq!(builder.applied_through(), ChangeSeq(3));
}

#[test]
fn applied_through_survives_reopen() {
    let dir = Dir::new();
    let builder = populate(&dir, english());
    assert_eq!(builder.applied_through(), ChangeSeq(1));
    drop(builder);
    let reopened = TantivyLexicalBuilder::open(&dir.index(), english()).expect("builder");
    assert_eq!(reopened.applied_through(), ChangeSeq(1));
    // The writer holds the directory lock; only one writer serves a component.
    assert!(TantivyLexicalBuilder::open(&dir.index(), english()).is_err());
    drop(reopened);
    // A non-Tantivy analyzer has no pipeline and is rejected.
    assert!(TantivyLexicalBuilder::open(&dir.index(), LexicalAnalyzer::DEFAULT).is_err());
}

#[test]
fn reopened_index_serves_committed_segments() {
    let dir = Dir::new();
    let builder = populate(&dir, english());
    drop(builder);
    let index = open(&dir, english());
    let query = words("coffee");
    assert_eq!(passages(&index, &query, UnitFilter::All, 5).len(), 1);
    assert!(index.disk_bytes() > 0);
    assert_eq!(index.analyzer(), english());
}

#[test]
fn malformed_queries_never_panic() {
    let dir = Dir::new();
    let _builder = populate(&dir, english());
    let index = open(&dir, english());
    let long = "a".repeat(4096);
    for expression in [
        "",
        "\"",
        "\"unbalanced",
        "*",
        "()",
        "\u{0}",
        "\"nul\u{0}inside\"*",
        long.as_str(),
        "\"a.*b\"*",
        "the and of",
    ] {
        let query = LexicalQuery::of_words(expression, WordStart::Typing);
        let result = index.search(&query, UnitFilter::All, 10);
        assert!(result.is_ok(), "{expression:?}: {result:?}");
    }
}

#[test]
fn insertion_order_does_not_change_the_ranking() {
    let first = Dir::new();
    let second = Dir::new();
    let mut builder = TantivyLexicalBuilder::open(&first.index(), portuguese()).expect("builder");
    let changes: Vec<PassageChange<'_>> = PASSAGES
        .iter()
        .map(|(id, file, text)| PassageChange::Upsert {
            id: PassageId(*id),
            file: FileId(*file),
            text,
        })
        .collect();
    builder.apply(&changes).expect("apply");
    builder.commit(ChangeSeq(1)).expect("commit");

    let mut reversed = TantivyLexicalBuilder::open(&second.index(), portuguese()).expect("builder");
    let changes: Vec<PassageChange<'_>> = PASSAGES
        .iter()
        .rev()
        .map(|(id, file, text)| PassageChange::Upsert {
            id: PassageId(*id),
            file: FileId(*file),
            text,
        })
        .collect();
    reversed.apply(&changes).expect("apply");
    reversed.commit(ChangeSeq(1)).expect("commit");

    let query = words("relatorio contas");
    let left = passages(&open(&first, portuguese()), &query, UnitFilter::All, 10);
    let right = passages(&open(&second, portuguese()), &query, UnitFilter::All, 10);
    assert_eq!(left, right);
    // `contas` is no start of `contract`: whole stemmed terms only.
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].unit, PassageId(3));
}

#[test]
fn a_form_of_several_tokens_needs_all_of_them() {
    let dir = Dir::new();
    let _builder = populate(&dir, english());
    let index = open(&dir, english());
    let found = |form: &str| {
        let mut query = words("annual");
        query.concepts[0].forms = vec![form.into()];
        passages(&index, &query, UnitFilter::All, 10)
            .iter()
            .map(|hit| hit.unit)
            .collect::<Vec<_>>()
    };
    assert_eq!(found("annual budget"), [PassageId(1)]);
    // Each token is in a passage, but no passage has both.
    assert_eq!(found("annual renewal"), []);
}

// SPEC-0010-R34: never another pair than the one of the query.
#[test]
fn a_pair_that_tantivy_cannot_honor_is_a_typed_error() {
    let dir = Dir::new();
    let _builder = populate(&dir, english());
    let index = open(&dir, english());
    let mut query = words("annual");
    query.bm25 = Bm25Parameters { k1: 0.9, b: 0.75 };
    assert!(matches!(
        index.search(&query, UnitFilter::All, 10),
        Err(IndexError::Backend { code: 1, .. })
    ));
    query.bm25.k1 = -1.0;
    assert!(matches!(
        index.search(&query, UnitFilter::All, 10),
        Err(IndexError::InvalidBm25Parameters)
    ));
}
