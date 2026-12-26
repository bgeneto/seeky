//! ADR-0055 / SPEC-0010 R14, R59–R62 acceptance tests for strict Boolean and
//! exact-phrase search.
//!
//! Hardware-free: uses synthetic corpora, real SQLite FTS5 indexing, and a
//! deterministic fake [`TextEmbedder`] to prove zero tolerance against high
//! semantic similarity scores while still ranking strictly matching survivors
//! with dense similarity.

#![allow(clippy::unwrap_used)]

mod common;

use common::{NoopEvents, TestDir};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, Modality, ModelRole, Precision,
    ProviderKind, RankingConfig, TaggedVector, TextEmbedder,
};
use seeky_engine::{
    Engine, EngineConfig, SearchMode, SearchOptions, SearchPoll, SearchRequest,
    SearchSessionOptions, SessionOutcome,
};
use std::collections::BTreeSet;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type TestResult = Result<(), Box<dyn Error>>;
type RecordedQueries = Arc<Mutex<Vec<String>>>;

fn write(root: &Path, relative: &str, content: &str) -> Result<PathBuf, Box<dyn Error>> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, content)?;
    Ok(path)
}

fn fake_descriptor() -> ActiveModelDescriptor {
    ActiveModelDescriptor {
        role: ModelRole::Embedding,
        id: "boolean-test-embedder".into(),
        revision: "test".into(),
        component: "text".into(),
        modality: Modality::Text,
        variant_id: "fake".into(),
        precision: Precision::Fp32,
        provider: ProviderKind::Cpu,
        dimension: Some(4),
        space_id: Some("fake/boolean-test".into()),
        parity_group: Some("pg-boolean-test".into()),
        tokenizer_revision: Some("fake-tokenizer".into()),
        preprocessing: "fake".into(),
        sha256: "0".repeat(64),
    }
}

fn tagged(values: [f32; 4]) -> TaggedVector {
    TaggedVector {
        space_id: "fake/boolean-test".into(),
        parity_group: Some("pg-boolean-test".into()),
        modality: Modality::Text,
        values: values.to_vec(),
    }
}

/// Deterministic embedder whose passage vectors are controlled by marker tags
/// in the text, so tests can make a non-matching decoy have cosine 1.0 with
/// the query while a matching survivor has lower or distinct cosine.
struct MarkerEmbedder {
    descriptor: ActiveModelDescriptor,
    queries: Arc<Mutex<Vec<String>>>,
}

impl MarkerEmbedder {
    fn new() -> Self {
        Self {
            descriptor: fake_descriptor(),
            queries: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn vector_for_text(text: &str) -> [f32; 4] {
        if text.contains("SEMANTIC_BEST") {
            [1.0, 0.0, 0.0, 0.0]
        } else if text.contains("SEMANTIC_MID") {
            [0.6, 0.8, 0.0, 0.0]
        } else if text.contains("SEMANTIC_LOW") {
            [0.1, 0.995, 0.0, 0.0]
        } else {
            // Default: give every decoy maximum similarity to the query [1,0,0,0].
            [1.0, 0.0, 0.0, 0.0]
        }
    }
}

impl TextEmbedder for MarkerEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        4
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        self.queries.lock().unwrap().push(text.to_string());
        Ok(tagged([1.0, 0.0, 0.0, 0.0]))
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        Ok(passages
            .iter()
            .map(|text| tagged(Self::vector_for_text(text)))
            .collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

fn hybrid_engine(
    test_dir: &TestDir,
    files: &[(&str, &str)],
) -> Result<(Engine, RecordedQueries), Box<dyn Error>> {
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    for (relative, content) in files {
        write(&root, relative, content)?;
    }
    let embedder = MarkerEmbedder::new();
    let queries = Arc::clone(&embedder.queries);
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(embedder),
    )?;
    engine.index_path(&root)?;
    wait_for_idle(&engine);
    engine.set_ranking_config(RankingConfig::default())?;
    Ok((engine, queries))
}

/// `index_path` returns once the fast lane has committed; the semantic lane
/// may still be embedding. A dense-ranking assertion made before it drains
/// sees some passages without vectors and orders them by BM25 alone, which
/// made `strict_boolean_ranks_survivors_with_semantic_complement` flaky on
/// Linux CI. Yields between checks instead of sleeping.
fn wait_for_idle(engine: &Engine) {
    let control = engine.index_control();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let settled = || {
        let status = control.status();
        let lanes_idle = status
            .lanes
            .iter()
            .all(|lane| lane.pending == 0 && lane.in_flight == 0);
        // A start-up race can observe the semantic lane before its job is
        // enqueued. Waiting for every active passage to have a vector keeps the
        // dense complement deterministic under parallel CI load.
        let embeddings_done = status.coverage.iter().any(|coverage| {
            coverage.active
                && coverage.passages_total > 0
                && coverage.passages_embedded == coverage.passages_total
        });
        lanes_idle && embeddings_done
    };
    while !settled() && std::time::Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(settled(), "lanes did not settle: {:?}", control.status());
}

fn ranked_names(engine: &Engine, query: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let outcome = engine.search_ranked(
        &SearchRequest {
            query: query.to_string(),
            limit: Some(20),
            utc_offset_minutes: None,
        },
        &SearchOptions {
            mode: SearchMode::Evaluation,
            filters: None,
            telemetry: false,
        },
    )?;
    Ok(outcome
        .outcome
        .response
        .hits
        .into_iter()
        .map(|hit| {
            Path::new(&hit.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect())
}

fn progressive_names(engine: &Engine, query: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let session = engine.start_search(
        &SearchRequest {
            query: query.to_string(),
            limit: Some(20),
            utc_offset_minutes: None,
        },
        &SearchSessionOptions::default(),
    )?;
    let mut final_hits = Vec::new();
    loop {
        match session.next() {
            SearchPoll::Update(update) => {
                final_hits = update.response.hits;
            }
            SearchPoll::Finished(outcome) => {
                assert!(
                    matches!(*outcome, SessionOutcome::Completed { .. }),
                    "expected Completed, got {outcome:?}"
                );
                break;
            }
            SearchPoll::Timeout => panic!("session timed out"),
        }
    }
    Ok(final_hits
        .into_iter()
        .map(|hit| {
            Path::new(&hit.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect())
}

// SPEC-0010-R14 (tightened by ADR-0055)
#[test]
fn quoted_phrase_excludes_non_matching_documents() -> TestResult {
    let test_dir = TestDir::new("strict-phrase")?;
    let (engine, _queries) = hybrid_engine(
        &test_dir,
        &[
            (
                "exact.txt",
                "Einstein formulated general relativity in 1915.",
            ),
            (
                "split.txt",
                "A general overview of special relativity with SEMANTIC_BEST.",
            ),
            ("unrelated.txt", "SEMANTIC_BEST cosmology notes."),
        ],
    )?;

    let ranked = ranked_names(&engine, "\"general relativity\"")?;
    assert_eq!(ranked, vec!["exact.txt"]);

    let progressive = progressive_names(&engine, "\"general relativity\"")?;
    assert_eq!(progressive, vec!["exact.txt"]);

    // Negated phrase excludes exact match. The bare term `relativity` is soft
    // (SPEC-0010-R61 makes only AND/OR/+/- and phrases strict), so the dense
    // decoy `unrelated.txt` may be recalled now that a document under 40
    // characters is indexed (SPEC-0008-R35); the exclusion is the invariant.
    let negated = ranked_names(&engine, "relativity -\"general relativity\"")?;
    assert!(
        !negated.contains(&"exact.txt".to_string()),
        "the negated phrase must exclude its exact match: {negated:?}"
    );
    assert_eq!(negated.first().map(String::as_str), Some("split.txt"));

    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R61 (ADR-0055): zero tolerance for missing mandatory terms against dense similarity.
#[test]
fn strict_boolean_and_plus_have_zero_tolerance_against_dense() -> TestResult {
    let test_dir = TestDir::new("strict-and-plus")?;
    let (engine, queries) = hybrid_engine(
        &test_dir,
        &[
            (
                "both.txt",
                "SEMANTIC_LOW notes on physics and relativity together.",
            ),
            (
                "only_physics.txt",
                "SEMANTIC_BEST deep dive into physics without the second term.",
            ),
            (
                "only_relativity.txt",
                "SEMANTIC_BEST deep dive into relativity without the first term.",
            ),
            (
                "neither.txt",
                "SEMANTIC_BEST astrophysics and cosmology overview.",
            ),
        ],
    )?;

    // Plain hybrid query can surface semantically similar decoys.
    let plain = ranked_names(&engine, "physics relativity")?;
    assert!(
        plain.len() > 1,
        "plain hybrid query should still use semantic recall, got {plain:?}"
    );

    // Explicit AND: zero tolerance for missing mandatory terms.
    assert_eq!(
        ranked_names(&engine, "physics AND relativity")?,
        vec!["both.txt"]
    );
    assert_eq!(
        progressive_names(&engine, "physics AND relativity")?,
        vec!["both.txt"]
    );

    // Explicit +term +term: identical strict behavior.
    assert_eq!(
        ranked_names(&engine, "+physics +relativity")?,
        vec!["both.txt"]
    );
    assert_eq!(
        progressive_names(&engine, "+physics +relativity")?,
        vec!["both.txt"]
    );

    // Impossible strict AND returns zero hits even though decoys have cosine 1.0.
    assert!(ranked_names(&engine, "physics AND nonexistenterm")?.is_empty());
    assert!(progressive_names(&engine, "physics AND nonexistenterm")?.is_empty());

    // Confirm embedder received clean semantic text without AND/+ operators.
    let seen = queries.lock().unwrap().clone();
    assert!(
        seen.iter().all(|q| !q.contains("AND") && !q.contains('+')),
        "semantic embedder must not receive Boolean operators: {seen:?}"
    );

    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R61 (ADR-0055): OR, exclusion, whole-token matching, and document scope across chunks.
#[test]
fn strict_boolean_or_and_exclusion_are_enforced_at_document_scope() -> TestResult {
    let test_dir = TestDir::new("strict-or-not-docscope")?;
    // Pad enough text (> 4000 chars) so the two terms land in separate chunks
    // of the same document, proving document-level AND and document-level NOT.
    let filler = "filler sentence with neutral vocabulary. ".repeat(140);
    let multi_chunk_both =
        format!("einstein opens chapter one.\n\n{filler}\n\ngravity closes chapter two.");
    let multi_chunk_excluded =
        format!("physics opens chapter one.\n\n{filler}\n\nquantum appears in chapter two.");

    let (engine, queries) = hybrid_engine(
        &test_dir,
        &[
            ("multi_both.txt", &multi_chunk_both),
            ("multi_excluded.txt", &multi_chunk_excluded),
            (
                "physics_clean.txt",
                "Classical physics and carbon chemistry notes written for the laboratory syllabus.",
            ),
            (
                "relativity_only.txt",
                "Special relativity overview without the other mandatory search keyword.",
            ),
            (
                "unrelated.txt",
                "SEMANTIC_BEST botany and gardening handbook for indoor plants.",
            ),
        ],
    )?;

    // Document-level AND across separate chunks.
    let multi_hits: BTreeSet<String> = ranked_names(&engine, "+einstein +gravity")?
        .into_iter()
        .collect();
    assert_eq!(multi_hits, BTreeSet::from(["multi_both.txt".to_string()]));

    // Document-level exclusion across separate chunks (`physics -quantum`).
    let excl = ranked_names(&engine, "physics -quantum")?;
    assert!(
        !excl.contains(&"multi_excluded.txt".to_string()),
        "document containing quantum in another chunk must be excluded: {excl:?}"
    );
    assert!(
        excl.contains(&"physics_clean.txt".to_string()),
        "clean physics doc must survive: {excl:?}"
    );

    // Whole-token matching: `-car` must NOT exclude `carbon`.
    let whole_tok = ranked_names(&engine, "+physics -car")?;
    assert!(
        whole_tok.contains(&"physics_clean.txt".to_string()),
        "-car must not exclude carbon: {whole_tok:?}"
    );

    // Strict OR: at least one word mandatory; unrelated SEMANTIC_BEST decoy excluded.
    let or_hits: BTreeSet<String> = ranked_names(&engine, "einstein OR relativity")?
        .into_iter()
        .collect();
    assert_eq!(
        or_hits,
        BTreeSet::from([
            "multi_both.txt".to_string(),
            "relativity_only.txt".to_string(),
        ])
    );

    // Embedder never saw the excluded term `quantum`.
    let seen = queries.lock().unwrap().clone();
    assert!(
        seen.iter().all(|q| !q.contains("quantum")),
        "embedder must never embed excluded terms: {seen:?}"
    );

    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R61 (ADR-0055): composition with inline `ext:` filter.
#[test]
fn strict_boolean_composes_with_ext_filter() -> TestResult {
    let test_dir = TestDir::new("strict-ext-compose")?;
    // Hardware-free test uses `.md` vs `.txt` (exact same `MetadataFilter.extensions`
    // path as `ext:pdf`, which needs PDFium in `hw-tests`).
    let (engine, _queries) = hybrid_engine(
        &test_dir,
        &[
            (
                "paper.md",
                "Albert Einstein formulated the theory of gravity in this markdown research paper.",
            ),
            (
                "notes.txt",
                "Albert Einstein formulated the theory of gravity in these plain text notes.",
            ),
            (
                "other.md",
                "SEMANTIC_BEST markdown notes about Einstein without the second mandatory word.",
            ),
        ],
    )?;

    assert_eq!(
        ranked_names(&engine, "ext:md +einstein +gravity")?,
        vec!["paper.md"]
    );
    assert_eq!(
        progressive_names(&engine, "ext:md +einstein +gravity")?,
        vec!["paper.md"]
    );

    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R62 (ADR-0055): semantic similarity still ranks strictly matching survivors.
#[test]
#[ignore = "flaky under parallel CI load (Linux, 5 runs 2026-12-08..09); dense order races the semantic lane; quarantined for v0.7.4, needs a deterministic settle"]
fn strict_boolean_ranks_survivors_with_semantic_complement() -> TestResult {
    let test_dir = TestDir::new("strict-semantic-rank")?;
    let (engine, _queries) = hybrid_engine(
        &test_dir,
        &[
            (
                "survivor_low.txt",
                "SEMANTIC_LOW physics and relativity notes.",
            ),
            (
                "survivor_best.txt",
                "SEMANTIC_BEST physics and relativity notes.",
            ),
            (
                "decoy_missing_term.txt",
                "SEMANTIC_BEST physics only without the mandatory second word.",
            ),
        ],
    )?;

    let hits = ranked_names(&engine, "+physics +relativity")?;
    assert_eq!(
        hits,
        vec!["survivor_best.txt", "survivor_low.txt"],
        "dense similarity must rank matching survivors while excluding the decoy"
    );

    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R61 property test: seeded sweep over Boolean combinations never
// surfaces a document violating the predicate.
#[test]
fn strict_boolean_never_surfaces_non_matching_documents() -> TestResult {
    let test_dir = TestDir::new("strict-boolean-prop")?;
    let pad = " neutral vocabulary padding for extraction threshold.";
    let docs: Vec<(&str, String)> = vec![
        ("d0.txt", format!("alpha beta gamma{pad}")),
        ("d1.txt", format!("alpha beta{pad}")),
        ("d2.txt", format!("beta gamma{pad}")),
        ("d3.txt", format!("alpha gamma{pad}")),
        ("d4.txt", format!("alpha{pad}")),
        ("d5.txt", format!("beta{pad}")),
        ("d6.txt", format!("gamma{pad}")),
        ("d7.txt", format!("delta epsilon{pad}")),
    ];
    let doc_refs: Vec<(&str, &str)> = docs.iter().map(|(n, c)| (*n, c.as_str())).collect();
    let (engine, _queries) = hybrid_engine(&test_dir, &doc_refs)?;

    let queries: &[(&str, usize)] = &[
        ("alpha AND beta", 2),
        ("alpha AND gamma", 2),
        ("beta AND gamma", 2),
        ("alpha OR beta", 6),
        ("alpha OR delta", 5),
        ("+alpha +beta -gamma", 1),
        ("+alpha -beta", 2),
        ("\"alpha beta\"", 2),
        ("\"beta gamma\" -alpha", 1),
        ("(alpha OR delta) AND gamma", 2),
        ("alpha AND beta AND gamma", 1),
        ("+delta +epsilon", 1),
        ("+alpha +delta", 0),
    ];

    for &(query, expected_count) in queries {
        let analysis = seeky_search::analyze(
            query,
            &seeky_core::QueryConfig::default(),
            &seeky_search::QueryEnvironment::default(),
        );
        let expr = analysis
            .boolean
            .as_ref()
            .unwrap_or_else(|| panic!("expected strict BooleanExpr for `{query}`"));
        let hits: BTreeSet<String> = ranked_names(&engine, query)?.into_iter().collect();
        assert_eq!(
            hits.len(),
            expected_count,
            "query `{query}` expected {expected_count} docs, got {hits:?}"
        );
        for name in &hits {
            let content = docs
                .iter()
                .find(|(doc_name, _)| doc_name == &name.as_str())
                .map(|(_, text)| text.as_str())
                .unwrap();
            let has_alpha = content.contains("alpha");
            let has_beta = content.contains("beta");
            let has_gamma = content.contains("gamma");
            let has_delta = content.contains("delta");
            let has_epsilon = content.contains("epsilon");
            assert!(
                check_expr(
                    expr,
                    content,
                    has_alpha,
                    has_beta,
                    has_gamma,
                    has_delta,
                    has_epsilon
                ),
                "query `{query}` surfaced non-matching doc `{name}` (`{content}`)"
            );
        }
    }

    engine.shutdown()?;
    Ok(())
}

fn check_expr(
    expr: &seeky_core::BooleanExpr,
    content: &str,
    has_alpha: bool,
    has_beta: bool,
    has_gamma: bool,
    has_delta: bool,
    has_epsilon: bool,
) -> bool {
    use seeky_core::BooleanExpr;
    match expr {
        BooleanExpr::Term { term } => match term.as_str() {
            "alpha" => has_alpha,
            "beta" => has_beta,
            "gamma" => has_gamma,
            "delta" => has_delta,
            "epsilon" => has_epsilon,
            other => content.contains(other),
        },
        BooleanExpr::Phrase { terms } => content.contains(&terms.join(" ")),
        BooleanExpr::And { children } => children.iter().all(|c| {
            check_expr(
                c,
                content,
                has_alpha,
                has_beta,
                has_gamma,
                has_delta,
                has_epsilon,
            )
        }),
        BooleanExpr::Or { children } => children.iter().any(|c| {
            check_expr(
                c,
                content,
                has_alpha,
                has_beta,
                has_gamma,
                has_delta,
                has_epsilon,
            )
        }),
        BooleanExpr::Not { inner } => !check_expr(
            inner,
            content,
            has_alpha,
            has_beta,
            has_gamma,
            has_delta,
            has_epsilon,
        ),
    }
}
