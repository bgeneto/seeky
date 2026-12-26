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
    ProviderKind, RankingConfig, TaggedVector, TextEmbedder, UnitFilter,
};
use seeky_engine::{
    Engine, EngineConfig, SearchMode, SearchOptions, SearchPoll, SearchRequest,
    SearchSessionOptions, SessionOutcome,
};
use seeky_store::{Store, StoreConfig, VolumeDiskSpace};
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
            typing: false,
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

/// The names of the files that the lexical index accepts for a query.
fn exact_set(test_dir: &TestDir, query: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let data_dir = test_dir.join("data");
    let store = Store::open(
        StoreConfig::new(data_dir.clone()),
        Arc::new(VolumeDiskSpace::new(data_dir)),
    )?;
    let snapshot = store.read()?;
    let analysis = seeky_search::analyze(
        query,
        &seeky_core::QueryConfig::default(),
        &seeky_search::QueryEnvironment::default(),
    );
    let expr = analysis.boolean.as_ref().ok_or("no Boolean constraint")?;
    let files = snapshot
        .lexical()?
        .ok_or("no lexical index")?
        .matching_files(expr, UnitFilter::All)?
        .ok_or("no exact set")?;
    let names = seeky_core::Hydration::hydrate_files(&snapshot, files.ids())?
        .into_iter()
        .map(|context| {
            Path::new(&context.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    Ok(sorted(names))
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

fn progressive_names(engine: &Engine, query: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let session = engine.start_search(
        &SearchRequest {
            query: query.to_string(),
            limit: Some(20),
            utc_offset_minutes: None,
            typing: false,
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

// SPEC-0010-R75 (ADR-0106): an excluded word in a name leaves the file out.
#[test]
fn a_minus_word_in_the_name_excludes_the_file() -> TestResult {
    let test_dir = TestDir::new("strict-minus-name")?;
    let (engine, _queries) = hybrid_engine(
        &test_dir,
        &[
            ("report.txt", "The quarterly budget of the first team."),
            ("draft-3.txt", "The quarterly budget of the second team."),
            ("Draft/plan.txt", "The quarterly budget of the third team."),
            ("drafts.txt", "The quarterly budget of the fourth team."),
            ("notes.md", "The quarterly budget of the fifth team."),
            // Without text, so only its name can hold a word.
            ("blank.txt", ""),
        ],
    )?;

    for (query, expected) in [
        (
            "budget -draft",
            &["drafts.txt", "notes.md", "report.txt"][..],
        ),
        // The extension is a word of the file name.
        ("budget -md -draft", &["drafts.txt", "report.txt"]),
        (
            "+budget -\"draft 3\" -drafts",
            &["notes.md", "plan.txt", "report.txt"],
        ),
    ] {
        assert_eq!(sorted(ranked_names(&engine, query)?), expected, "{query}");
        assert_eq!(
            sorted(progressive_names(&engine, query)?),
            expected,
            "{query}"
        );
    }
    engine.shutdown()?;

    // A query of exclusions only has no words to rank by, so its exact set is
    // read from the store: it starts from all files, also those without text.
    assert_eq!(exact_set(&test_dir, "-budget -draft")?, ["blank.txt"]);
    Ok(())
}

// SPEC-0010-R75 (ADR-0106): a required word can stand in a name, also the name
// of a file without text.
#[test]
fn a_plus_word_in_the_name_keeps_the_file() -> TestResult {
    let test_dir = TestDir::new("strict-plus-name")?;
    let (engine, _queries) = hybrid_engine(
        &test_dir,
        &[
            ("invoice.txt", ""),
            ("Invoice/scan.txt", "The total of the first order."),
            ("order.txt", "The invoice of the second order."),
            ("invoices.txt", "The total of the third order."),
            ("Or\u{e7}amento.md", "The total of the fourth order."),
        ],
    )?;

    for (query, expected) in [
        ("+invoice", &["invoice.txt", "order.txt", "scan.txt"][..]),
        // One word in the name, the other in the text.
        ("+invoice +total", &["scan.txt"]),
        ("+orcamento", &["Or\u{e7}amento.md"]),
        ("+md", &["Or\u{e7}amento.md"]),
    ] {
        assert_eq!(sorted(ranked_names(&engine, query)?), expected, "{query}");
        assert_eq!(
            sorted(progressive_names(&engine, query)?),
            expected,
            "{query}"
        );
    }
    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R75, R14: a phrase stands in one passage, in the file name, or in
// the name of one folder.
#[test]
fn a_phrase_in_a_name_matches() -> TestResult {
    let test_dir = TestDir::new("strict-phrase-name")?;
    let (engine, _queries) = hybrid_engine(
        &test_dir,
        &[
            ("annual report.txt", ""),
            ("annual-report.md", "Figures of the first team."),
            ("Annual Report/figures.txt", "Figures of the second team."),
            ("report annual.txt", "Figures of the third team."),
            ("annual/report.txt", "Figures of the fourth team."),
            ("text.txt", "The annual report of the fifth team."),
        ],
    )?;

    let expected = [
        "annual report.txt",
        "annual-report.md",
        "figures.txt",
        "text.txt",
    ];
    assert_eq!(
        sorted(ranked_names(&engine, "\"annual report\"")?),
        expected
    );
    assert_eq!(
        sorted(progressive_names(&engine, "\"annual report\"")?),
        expected
    );
    // The extension belongs to the file name.
    assert_eq!(
        sorted(ranked_names(&engine, "\"report md\"")?),
        ["annual-report.md"]
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R75: the registered folder and what lies above it are not words of
// any file.
#[test]
fn a_word_of_the_root_path_never_matches() -> TestResult {
    let test_dir = TestDir::new("strict-zanzibar")?;
    // The registered folder is `corpus`, below a folder that has `zanzibar` in
    // its name.
    let (engine, _queries) = hybrid_engine(
        &test_dir,
        &[("physics.txt", "Notes on physics for the laboratory.")],
    )?;

    for query in [
        "+corpus",
        "+zanzibar",
        "\"corpus physics\"",
        "physics AND corpus",
    ] {
        assert!(ranked_names(&engine, query)?.is_empty(), "{query}");
    }
    assert_eq!(
        ranked_names(&engine, "physics -corpus -zanzibar")?,
        ["physics.txt"]
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R61, R75 property test: seeded sweep over Boolean combinations
// returns exactly the files that a model of the text and the names accepts.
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
        // Files whose names hold words: without text, below a folder, and
        // with a phrase.
        ("alpha.txt", String::new()),
        ("gamma/d8.txt", format!("beta again{pad}")),
        ("beta gamma.txt", format!("plain{pad}")),
        ("delta/d9.txt", String::new()),
    ];
    let doc_refs: Vec<(&str, &str)> = docs.iter().map(|(n, c)| (*n, c.as_str())).collect();
    let (engine, _queries) = hybrid_engine(&test_dir, &doc_refs)?;

    let queries: &[(&str, usize)] = &[
        ("alpha AND beta", 2),
        ("alpha AND gamma", 2),
        ("beta AND gamma", 4),
        ("alpha OR beta", 9),
        ("alpha OR delta", 7),
        ("+alpha +beta -gamma", 1),
        ("+alpha -beta", 3),
        ("+beta -gamma", 2),
        ("\"alpha beta\"", 2),
        ("\"beta gamma\" -alpha", 2),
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
        let matching: BTreeSet<String> = docs
            .iter()
            .filter(|(path, text)| model_accepts(expr, &places(path, text)))
            .map(|(path, _)| path.rsplit('/').next().unwrap().to_string())
            .collect();
        assert_eq!(matching.len(), expected_count, "the model, for `{query}`");
        let hits: BTreeSet<String> = ranked_names(&engine, query)?.into_iter().collect();
        assert_eq!(hits, matching, "query `{query}`");
    }

    engine.shutdown()?;
    Ok(())
}

/// Where a file can hold a word or a phrase (SPEC-0010-R75): its text, its
/// file name with the extension, and each folder by itself.
fn places(path: &str, text: &str) -> Vec<Vec<String>> {
    std::iter::once(text)
        .chain(path.split('/'))
        .map(|place| {
            place
                .split(|character: char| !character.is_alphanumeric())
                .filter(|token| !token.is_empty())
                .map(str::to_lowercase)
                .collect()
        })
        .collect()
}

fn model_accepts(expr: &seeky_core::BooleanExpr, places: &[Vec<String>]) -> bool {
    use seeky_core::BooleanExpr;
    match expr {
        BooleanExpr::Term { term } => places.iter().any(|place| place.contains(term)),
        BooleanExpr::Phrase { terms } => places
            .iter()
            .any(|place| place.windows(terms.len()).any(|window| window == terms)),
        BooleanExpr::And { children } => children.iter().all(|c| model_accepts(c, places)),
        BooleanExpr::Or { children } => children.iter().any(|c| model_accepts(c, places)),
        BooleanExpr::Not { inner } => !model_accepts(inner, places),
    }
}
