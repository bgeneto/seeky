//! The one relevance score in the search of the engine (SPEC-0010-R84, R86 to
//! R92; ADR-0110), over a real store.
//!
//! Hardware-free: a lexical engine, a fake embedder whose vectors are all
//! equal unless a test asks for others, and a fake reranker.

#![allow(clippy::unwrap_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, CrossEncoderReranker, DegradeReason, GovernorHint,
    InferError, Modality, ModelRole, Precision, ProviderKind, QueryClass, RerankOptions,
    RerankOutcome, SkipReason, TaggedVector, TextEmbedder,
};
use seeky_engine::{
    Emission, Engine, EngineConfig, RankedOutcome, RankingConfig, Rarity, Replay, ScoreMeasurement,
    SearchMode, SearchOptions, SearchPoll, SearchRequest, SearchSession, SearchSessionOptions,
    SearchUpdate,
};
use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn Error>>;

const DIMENSION: usize = 384;

/// Every text has one vector, so every passage has the same cosine.
struct EqualEmbedder(ActiveModelDescriptor, bool, Option<f64>);

impl EqualEmbedder {
    fn new() -> Self {
        Self::varied(false)
    }

    /// With `varied`, passages of different lengths have different cosines.
    fn varied(varied: bool) -> Self {
        let descriptor = ActiveModelDescriptor {
            role: ModelRole::Embedding,
            id: "fake-embedder".into(),
            revision: "test".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: "fake".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: Some(DIMENSION as u32),
            space_id: Some("fake/test".into()),
            parity_group: Some("pg-fake".into()),
            tokenizer_revision: Some("fake-tokenizer".into()),
            preprocessing: "fake".into(),
            sha256: "0".repeat(64),
        };
        Self(descriptor, varied, None)
    }

    fn vector() -> TaggedVector {
        TaggedVector {
            space_id: "fake/test".into(),
            parity_group: Some("pg-fake".into()),
            modality: Modality::Text,
            values: vec![0.25_f32; DIMENSION],
        }
    }
}

impl TextEmbedder for EqualEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.0
    }

    fn dimension(&self) -> u32 {
        DIMENSION as u32
    }

    fn usual_cosine_range(&self) -> Option<f64> {
        self.2
    }

    fn embed_query(&self, _text: &str) -> Result<TaggedVector, InferError> {
        Ok(Self::vector())
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        Ok(passages
            .iter()
            .map(|text| {
                let mut vector = Self::vector();
                if self.1 {
                    vector.values[0] = (text.len() % 17) as f32 / 4.0;
                }
                vector
            })
            .collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

fn write_all(
    test_dir: &TestDir,
    files: &[(&str, &str)],
) -> Result<std::path::PathBuf, Box<dyn Error>> {
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    for (relative, content) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, content)?;
    }
    Ok(root)
}

/// An engine without a model over `files`.
fn lexical(test_dir: &TestDir, files: &[(&str, &str)]) -> Result<Engine, Box<dyn Error>> {
    let root = write_all(test_dir, files)?;
    let engine = lexical_engine(test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&root)?;
    Ok(engine)
}

/// The same with the fake embedder.
fn hybrid(test_dir: &TestDir, files: &[(&str, &str)]) -> Result<Engine, Box<dyn Error>> {
    let root = write_all(test_dir, files)?;
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(EqualEmbedder::new()),
    )?;
    engine.index_path(&root)?;
    Ok(engine)
}

fn request(query: &str) -> SearchRequest {
    SearchRequest {
        query: query.to_string(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    }
}

fn ranked(engine: &Engine, query: &str) -> Result<RankedOutcome, Box<dyn Error>> {
    let options = SearchOptions {
        mode: SearchMode::Evaluation,
        filters: None,
        telemetry: false,
    };
    Ok(engine.search_ranked(&request(query), &options)?)
}

fn name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// The file names of the results, in their order.
fn files_of(outcome: &RankedOutcome) -> Vec<String> {
    outcome
        .outcome
        .response
        .hits
        .iter()
        .map(|hit| name_of(&hit.path))
        .collect()
}

/// The text part and the number of codes of the result of `file`.
fn parts_of(outcome: &RankedOutcome, file: &str) -> (f64, u32) {
    let at = files_of(outcome)
        .iter()
        .position(|name| name == file)
        .unwrap_or_else(|| panic!("{file} is not a result"));
    let result = &outcome.ranking.score.last().unwrap().results[at];
    (result.text, result.codes)
}

/// The file names with the bits of their text parts.
fn text_parts(outcome: &RankedOutcome) -> Vec<(String, u64)> {
    let parts = &outcome.ranking.score.last().unwrap().results;
    files_of(outcome)
        .into_iter()
        .zip(parts.iter().map(|result| result.text.to_bits()))
        .collect()
}

/// A paragraph that fills one passage and begins with `words`.
fn paragraph(words: &str) -> String {
    let filler = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod. ";
    format!("{words}. {}", filler.repeat(13))
}

/// A file of one passage for each of `words`.
fn passages(words: &[&str]) -> String {
    words
        .iter()
        .map(|words| paragraph(words))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// SPEC-0010-R87: more passages with less do not add up to a passage with more.
#[test]
fn a_document_is_worth_its_best_candidate() -> TestResult {
    let test_dir = TestDir::new("score-best")?;
    let many = passages(&["atlas", "atlas", "atlas", "atlas", "atlas"]);
    let one = passages(&["atlas budget forecast"]);
    let engine = lexical(&test_dir, &[("many.txt", &many), ("one.txt", &one)])?;
    let found = ranked(&engine, "atlas budget forecast")?;
    assert_eq!(files_of(&found), ["one.txt", "many.txt"]);
    // The score of the document is that of the passage that is shown, and the
    // other passages of the file are candidates that add nothing.
    let list = found.ranking.score.last().unwrap();
    assert_eq!(list.results.len(), 2);
    assert_eq!(found.ranking.hits[1].ranks.len(), 1);
    let shown = found.outcome.response.hits[1].score;
    let expected = (list.results[1].text / list.results[0].text * 1000.0).round() / 1000.0;
    assert!((shown - expected).abs() < 2e-3, "{shown} {expected}");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R87, R81: a function word is no concept, so one more of them
/// changes no score of the same candidates.
#[test]
fn one_more_function_word_changes_nothing() -> TestResult {
    let test_dir = TestDir::new("score-function-word")?;
    let engine = hybrid(
        &test_dir,
        &[
            ("a.txt", "The atlas budget of the year."),
            ("b.txt", "The atlas of the coast."),
            ("c.txt", "The budget, the budget, and no more."),
        ],
    )?;
    let short = ranked(&engine, "atlas budget")?;
    let long = ranked(&engine, "the atlas of budget")?;
    assert_eq!(text_parts(&short), text_parts(&long));
    assert_eq!(short.ranking.hits.len(), long.ranking.hits.len());
    for (short, long) in short.ranking.hits.iter().zip(&long.ranking.hits) {
        assert_eq!((&short.doc_id, short.score), (&long.doc_id, long.score));
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R87: the class decides the stages only.
#[test]
fn the_class_changes_no_order() -> TestResult {
    let test_dir = TestDir::new("score-class")?;
    let engine = hybrid(
        &test_dir,
        &[
            ("atlas.txt", "A short note on the budget."),
            ("notes.txt", "The budget, the budget, the budget."),
            (
                "other.txt",
                "One line of the budget among many other words of this note.",
            ),
        ],
    )?;
    let mut config = RankingConfig::default();
    config.rerank.enabled = false;
    engine.set_ranking_config(config.clone())?;
    let query = "atlas \"the budget\"";
    let navigational = ranked(&engine, query)?;
    assert_eq!(navigational.ranking.query_class, QueryClass::Navigational);
    assert_eq!(files_of(&navigational).len(), 3);

    // The phrase of two words is not short any more.
    config.query.class_rules.navigational_max_phrase_terms = 1;
    engine.set_ranking_config(config)?;
    let mixed = ranked(&engine, query)?;
    assert_eq!(mixed.ranking.query_class, QueryClass::Mixed);
    assert_eq!(files_of(&mixed), files_of(&navigational));
    assert_eq!(text_parts(&mixed), text_parts(&navigational));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R88: a file with the code of the query stands before every file
/// without it, whatever their scores are.
#[test]
fn files_with_the_code_come_first() -> TestResult {
    let test_dir = TestDir::new("score-codes-first")?;
    let deep = passages(&["Minutes of the meeting", "Invoice ab1234 is paid"]);
    let engine = lexical(
        &test_dir,
        &[
            (
                "budget-forecast.txt",
                "Budget forecast, budget forecast, budget forecast.",
            ),
            ("deep.txt", &deep),
            ("ab1234.txt", "A scanned page."),
        ],
    )?;
    let found = ranked(&engine, "budget forecast ab1234")?;
    let order = files_of(&found);
    assert_eq!(order[2], "budget-forecast.txt", "{order:?}");
    assert_eq!(parts_of(&found, "deep.txt").1, 1);
    assert_eq!(parts_of(&found, "ab1234.txt").1, 1);
    let (text, codes) = parts_of(&found, "budget-forecast.txt");
    assert_eq!(codes, 0);
    assert!(text > parts_of(&found, "deep.txt").0, "{text}");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R88: a code that no candidate file has changes no order and no
/// score.
#[test]
fn a_code_that_no_file_has_changes_nothing() -> TestResult {
    let test_dir = TestDir::new("score-unknown-code")?;
    let engine = hybrid(
        &test_dir,
        &[
            ("a.txt", "Budget forecast for the year."),
            ("b.txt", "Forecast of rain."),
            ("c.txt", "Budget, budget, budget."),
        ],
    )?;
    let plain = ranked(&engine, "budget forecast")?;
    let with_code = ranked(&engine, "budget forecast zz9999")?;
    assert_eq!(files_of(&plain).len(), 3);
    assert_eq!(text_parts(&with_code), text_parts(&plain));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R88: the cut by text and the cut by name take the files with the
/// code first, so that a small depth does not lose them. A
/// query with a code still finds the files that lack it.
#[test]
fn the_cut_keeps_the_passages_that_have_the_code() -> TestResult {
    let test_dir = TestDir::new("score-cut")?;
    let weak = paragraph("The order ab1234 among many other words");
    let engine = lexical(
        &test_dir,
        &[
            ("strong.txt", "Budget forecast, budget forecast, budget."),
            ("weak.txt", &weak),
            ("budget-forecast.txt", "Nothing."),
            ("list-ab1234.txt", "Nothing at all."),
        ],
    )?;
    for (lexical_depth, name_depth, first) in [(1, 0, "weak.txt"), (0, 1, "list-ab1234.txt")] {
        let mut config = RankingConfig::default();
        config.candidate.lexical = lexical_depth;
        config.candidate.filename = name_depth;
        engine.set_ranking_config(config)?;
        let found = ranked(&engine, "budget forecast ab1234")?;
        assert_eq!(files_of(&found), [first]);
    }

    engine.set_ranking_config(RankingConfig::default())?;
    let all = ranked(&engine, "budget forecast ab1234")?;
    assert_eq!(files_of(&all).len(), 4);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R94: passages with one text take one place of a list, so that a
/// copied text does not push the other files out of it.
#[test]
fn equal_passages_take_one_candidate_slot() -> TestResult {
    let test_dir = TestDir::new("score-equal")?;
    let engine = lexical(
        &test_dir,
        &[
            ("one.txt", "Budget, budget, budget."),
            ("two.txt", "Budget, budget, budget."),
            ("three.txt", "Budget, budget, budget."),
            (
                "other.txt",
                "A long note about many things and one budget at the end.",
            ),
        ],
    )?;
    let mut config = RankingConfig::default();
    config.candidate.lexical = 2;
    config.candidate.filename = 0;
    engine.set_ranking_config(config.clone())?;
    // The three equal files are one result (R76) and take one of two places.
    let found = files_of(&ranked(&engine, "budget")?);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.contains(&"other.txt".to_string()), "{found:?}");

    // Off, the depth counts passages: two equal ones fill it.
    config.candidate.passages_per_document = 0;
    engine.set_ranking_config(config)?;
    let found = files_of(&ranked(&engine, "budget")?);
    assert_eq!(found.len(), 1, "{found:?}");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R84: a candidate that one list brought has the counts of all of
/// them: the name of a file that the text found, and the text of a file that
/// its name found.
#[test]
fn each_source_gets_the_evidence_of_the_others() -> TestResult {
    let test_dir = TestDir::new("score-sources")?;
    let engine = lexical(
        &test_dir,
        &[
            // By text only: its folder has the other word.
            ("atlas/one.txt", "The budget of the year."),
            ("two.txt", "The budget of one year."),
            // By name only, and its text holds the word too.
            (
                "atlas.txt",
                "A long note about many things and one budget at the end.",
            ),
        ],
    )?;
    let mut config = RankingConfig::default();
    config.candidate.lexical = 2;
    config.candidate.filename = 1;
    engine.set_ranking_config(config.clone())?;
    let found = ranked(&engine, "atlas budget")?;
    assert_eq!(files_of(&found), ["atlas.txt", "one.txt", "two.txt"]);
    assert!(parts_of(&found, "one.txt").0 > 2.0 * parts_of(&found, "two.txt").0);

    // The file that the name brought has both words only with the count of its
    // text: without it, it would not be before the folder.
    config.score.name_weight = 0.0;
    config.score.folder_weight = 0.1;
    engine.set_ranking_config(config)?;
    let without_name = ranked(&engine, "atlas budget")?;
    assert!(parts_of(&without_name, "atlas.txt").0 > 0.0);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R84, R63: a word that the search by text left out, as too common,
/// is counted in the text of each candidate.
#[test]
fn a_word_left_out_of_the_full_text_still_counts() -> TestResult {
    let test_dir = TestDir::new("score-left-out")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    for number in 0..1_000 {
        std::fs::write(
            root.join(format!("note-{number:04}.txt")),
            format!("report number {number}"),
        )?;
    }
    std::fs::write(root.join("both.txt"), "atlas report of the coast")?;
    std::fs::write(root.join("only.txt"), "atlas survey of the coast")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&root)?;
    let mut config = RankingConfig::default();
    config.candidate.filename = 0;
    engine.set_ranking_config(config)?;
    let found = ranked(&engine, "atlas report")?;
    assert_eq!(files_of(&found), ["both.txt", "only.txt"]);
    let (both, only) = (
        parts_of(&found, "both.txt").0,
        parts_of(&found, "only.txt").0,
    );
    assert!(both > only, "{both} {only}");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R86: without a list by meaning the score is the text part, and
/// files without a text or a list have no meaning part.
#[test]
fn without_vectors_the_order_is_the_text_order() -> TestResult {
    let test_dir = TestDir::new("score-no-vectors")?;
    let engine = lexical(
        &test_dir,
        &[
            ("a.txt", "Budget forecast, budget forecast."),
            ("b.txt", "Forecast of rain."),
            (
                "c.txt",
                "The budget forecast of a year with many other words.",
            ),
        ],
    )?;
    let found = ranked(&engine, "budget forecast")?;
    let list = found.ranking.score.last().unwrap();
    assert_eq!(list.meaning_list, None);
    assert!(list.results.iter().all(|result| result.meaning == 0.0));
    let texts: Vec<f64> = list.results.iter().map(|result| result.text).collect();
    assert_eq!(texts.len(), 3);
    assert!(texts.windows(2).all(|pair| pair[0] > pair[1]), "{texts:?}");
    for (hit, text) in found.outcome.response.hits.iter().zip(&texts) {
        assert!((hit.score - (text / texts[0] * 1000.0).round() / 1000.0).abs() < 2e-3);
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R85: a search without a letter or digit has no word of which any
/// file could have a count. The search by meaning answers it.
#[test]
fn a_search_without_a_letter_answers() -> TestResult {
    let test_dir = TestDir::new("score-no-letter")?;
    let engine = hybrid(
        &test_dir,
        &[
            ("a.txt", "Budget forecast for the year."),
            ("b.txt", "Forecast of rain."),
            ("c.txt", "A list of the coast."),
        ],
    )?;
    for query in ["???", "\u{1F642}"] {
        let response = engine.search(&request(query))?;
        let mut found: Vec<String> = response.hits.iter().map(|hit| name_of(&hit.path)).collect();
        found.sort();
        assert_eq!(found, ["a.txt", "b.txt", "c.txt"], "{query}");
        assert!(response.hits.iter().all(|hit| hit.score.is_finite()));

        let list = ranked(&engine, query)?.ranking.score.pop().unwrap();
        assert!(list.meaning_list.is_some(), "{query}");
        assert_eq!(list.cover, 0.0);
        assert!(list.results.iter().all(|result| result.text == 0.0));
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R93: every value of the score section reaches the search.
#[test]
fn every_value_of_the_score_reaches_it() -> TestResult {
    let test_dir = TestDir::new("score-knobs")?;
    let root = write_all(
        &test_dir,
        &[
            ("atlas.txt", "A list of the coast."),
            ("rain.txt", "Rain all day."),
            (
                "apart.txt",
                &passages(&["zebra zebra zebra", "nothing", "quartz"]),
            ),
            (
                "forecast/pages.txt",
                &passages(&["atlas of the coast", "budget of the year"]),
            ),
            ("short.txt", "Budget, budget."),
            (
                "full.txt",
                "Atlas budget, with a longer text than the others.",
            ),
        ],
    )?;
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(EqualEmbedder::varied(true)),
    )?;
    engine.index_path(&root)?;
    let observed = |config: RankingConfig, query: &str| -> Result<String, Box<dyn Error>> {
        engine.set_ranking_config(config)?;
        Ok(format!("{:?}", ranked(&engine, query)?.ranking.score))
    };
    type Change = fn(&mut RankingConfig);
    // One query that a candidate has all of, and one that none has all of.
    let (full, part) = ("atlas budget", "atlas budget forecast rain");
    let knobs: [(&str, &str, Change); 10] = [
        ("saturation", full, |c| c.score.saturation = 3.0),
        ("name_weight", full, |c| c.score.name_weight = 1.0),
        ("folder_weight", part, |c| c.score.folder_weight = 30.0),
        ("document_weight", full, |c| c.score.document_weight = 5.0),
        ("text_power", full, |c| c.score.text_power = 1.0),
        ("meaning_height", full, |c| c.score.meaning_height = 1.0),
        ("share_min", full, |c| c.score.share_min = 0.3),
        ("share_slope", part, |c| c.score.share_slope = 0.2),
        ("share_max", part, |c| c.score.share_max = 0.2),
        ("cover_saturation", "zebra quartz", |c| {
            c.score.cover_saturation = 0.001;
        }),
    ];
    for (name, query, change) in knobs {
        let mut config = RankingConfig::default();
        change(&mut config);
        let mut base = RankingConfig::default();
        // Without a passage that has all words, the cover comes from the other
        // passages of a file: `zebra` and `quartz` are in two of one file.
        if name == "cover_saturation" {
            for config in [&mut config, &mut base] {
                config.candidate.lexical = 1;
                config.candidate.filename = 0;
                config.candidate.dense = 0;
            }
        }
        assert_ne!(observed(config, query)?, observed(base, query)?, "{name}");
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R92
#[test]
fn the_diagnostics_carry_the_parts_of_the_score() -> TestResult {
    let test_dir = TestDir::new("score-diagnostics")?;
    let engine = hybrid(
        &test_dir,
        &[
            ("a.txt", "Budget forecast ab1234."),
            ("b.txt", "Forecast of rain."),
            ("forecast-budget.txt", ""),
        ],
    )?;
    let found = ranked(&engine, "budget forecast ab1234")?;
    let list = found.ranking.score.last().unwrap();
    // A query with a code may stop at `Hybrid`.
    assert_eq!(list.emission, Emission::Hybrid);
    assert!(list.cover > 0.99 && list.cover <= 1.0, "{}", list.cover);
    assert!(
        (list.meaning_share - 0.2).abs() < 0.03,
        "{}",
        list.meaning_share
    );
    let range = list.meaning_list.unwrap();
    assert!(range.lowest <= range.highest && range.highest > 0.99);
    assert_eq!(list.usual_difference, None);
    let hits = &found.outcome.response.hits;
    assert_eq!(list.results.len(), hits.len());
    for (result, hit) in list.results.iter().zip(hits) {
        assert_eq!(
            (&result.doc_id, result.passage_id.0),
            (&hit.doc_id, hit.chunk_id)
        );
        assert!(result.text > 0.0 && result.meaning == 0.0, "{result:?}");
    }
    assert_eq!(
        list.results
            .iter()
            .map(|result| result.codes)
            .collect::<Vec<_>>(),
        [1, 0, 0]
    );
    let json = serde_json::to_string(&found.ranking)?;
    assert!(
        !json.contains("forecast"),
        "diagnostics hold content: {json}"
    );

    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R90, R76: the quick list shows the files of one text once, and
/// says of the other.
#[test]
fn the_quick_list_shows_a_document_once() -> TestResult {
    let test_dir = TestDir::new("score-quick-copies")?;
    let engine = hybrid(
        &test_dir,
        &[
            ("one.txt", "Budget forecast of the year."),
            ("old/two.txt", "Budget forecast of the year."),
            ("other.txt", "A forecast."),
        ],
    )?;
    let mut config = RankingConfig::default();
    config.rerank.enabled = false;
    engine.set_ranking_config(config)?;
    let session = engine.start_search(
        &request("budget forecast"),
        &SearchSessionOptions::default(),
    )?;
    let updates = drain(&session);
    let quick = &updates[0];
    assert_eq!(quick.stage, Emission::Instant);
    let shown: Vec<String> = quick
        .response
        .hits
        .iter()
        .map(|hit| name_of(&hit.path))
        .collect();
    assert_eq!(shown, ["one.txt", "other.txt"]);
    assert_eq!(
        quick.response.hits[0]
            .copies
            .as_ref()
            .map(|copies| copies.count),
        Some(1)
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R90, R88: the quick list has the order of the text part, with the
/// files of a code first.
#[test]
fn the_quick_list_is_ordered_by_the_text_part() -> TestResult {
    let test_dir = TestDir::new("score-quick-order")?;
    let files = [
        ("budget.txt", "A list of things. The budget is one of them."),
        (
            "notes.txt",
            "Budget forecast, budget forecast, budget forecast.",
        ),
        ("ab1234.txt", "A scanned page."),
    ];
    let root = write_all(&test_dir, &files)?;
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(EqualEmbedder::new()),
    )?;
    engine.index_path(&root)?;
    let mut config = RankingConfig::default();
    config.rerank.enabled = false;
    engine.set_ranking_config(config)?;
    let session = engine.start_search(
        &request("budget forecast ab1234"),
        &SearchSessionOptions::default(),
    )?;
    let updates = drain(&session);
    let quick = &updates[0];
    assert_eq!(quick.stage, Emission::Instant);
    let shown: Vec<String> = quick
        .response
        .hits
        .iter()
        .map(|hit| name_of(&hit.path))
        .collect();
    assert_eq!(shown, ["ab1234.txt", "notes.txt", "budget.txt"]);
    // Without vectors the last list has the same order: the score is the text
    // part.
    let last: Vec<String> = updates
        .last()
        .map(|update| {
            update
                .response
                .hits
                .iter()
                .map(|hit| name_of(&hit.path))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(last, shown);
    let scores: Vec<f64> = quick.response.hits.iter().map(|hit| hit.score).collect();
    assert!(scores[1] > scores[2], "{scores:?}");
    engine.shutdown()?;
    Ok(())
}

/// Drain a session to its end.
fn drain(session: &SearchSession) -> Vec<SearchUpdate> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut updates = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "the session did not end");
        match session.next_timeout(Duration::from_millis(50)) {
            SearchPoll::Update(update) => updates.push(*update),
            SearchPoll::Timeout => {}
            SearchPoll::Finished(_) => return updates,
        }
    }
}

/// SPEC-0010-R84, R87: a search of the application, which reads through its own
/// adapters, has the same counts and the same order as the search that the
/// evaluation runs.
#[test]
fn a_session_gets_the_evidence_of_the_names() -> TestResult {
    let test_dir = TestDir::new("score-session")?;
    let engine = hybrid(
        &test_dir,
        &[
            ("a.txt", "Budget, budget, budget, budget."),
            ("forecast/b.txt", "The budget of the year."),
            ("c.txt", "A forecast."),
        ],
    )?;
    let mut config = RankingConfig::default();
    config.candidate.filename = 0;
    engine.set_ranking_config(config.clone())?;
    let without_names = files_of(&ranked(&engine, "budget forecast")?);
    config.candidate.filename = 1;
    engine.set_ranking_config(config)?;
    let blocking = files_of(&ranked(&engine, "budget forecast")?);
    assert_eq!(blocking[0], "b.txt");
    assert_ne!(blocking, without_names, "the folder must decide the order");

    let session = engine.start_search(
        &request("budget forecast"),
        &SearchSessionOptions::default(),
    )?;
    let updates = drain(&session);
    for update in updates
        .iter()
        .filter(|update| update.stage != Emission::Instant)
    {
        let shown: Vec<String> = update
            .response
            .hits
            .iter()
            .map(|hit| name_of(&hit.path))
            .collect();
        assert_eq!(shown, blocking, "{:?}", update.stage);
    }
    assert!(
        updates
            .iter()
            .any(|update| update.stage == Emission::Refined)
    );
    engine.shutdown()?;
    Ok(())
}

/// A logit of 40 for a passage that has the word, of -40 for every other one;
/// without a word, every call fails.
struct MarkedReranker(ActiveModelDescriptor, Option<&'static str>);

impl MarkedReranker {
    fn new(word: Option<&'static str>) -> Arc<Self> {
        let mut descriptor = EqualEmbedder::new().0;
        descriptor.role = ModelRole::Rerank;
        Arc::new(Self(descriptor, word))
    }
}

impl CrossEncoderReranker for MarkedReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.0
    }

    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        let word = self.1.ok_or(InferError::NonFiniteOutput)?;
        Ok(passages
            .iter()
            .map(|text| if text.contains(word) { 40.0 } else { -40.0 })
            .collect())
    }
}

/// Files with and without the code `ab1234`, all with the phrase of
/// `CODE_QUERY`, over a lexical engine. All have one modification time, so that
/// the path breaks a tie.
fn coded(test_dir: &TestDir) -> Result<Engine, Box<dyn Error>> {
    let root = write_all(
        test_dir,
        &[
            (
                "code.txt",
                "Invoice ab1234. The budget forecast among many other words of this page.",
            ),
            (
                "weak.txt",
                "The budget forecast of a long year with many other words in it, as noted.",
            ),
            (
                "strong.txt",
                "Budget forecast, budget forecast, budget forecast.",
            ),
            ("tie-b.txt", "Budget forecast omega."),
            ("tie-a.txt", "Budget forecast alpha."),
        ],
    )?;
    let one_time = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for entry in std::fs::read_dir(&root)? {
        let file = std::fs::File::options().write(true).open(entry?.path())?;
        file.set_modified(one_time)?;
    }
    let engine = lexical_engine(test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&root)?;
    Ok(engine)
}

/// A code query is of class `identifier`, which asks no reranker; the quoted
/// phrase makes it one that does.
const CODE_QUERY: &str = "\"budget forecast\" ab1234";

fn reranking() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    config.rerank.weight = 1.0;
    config
}

/// SPEC-0010-R91, R88, R89: after the reranker a file with the code stays before
/// one without, also when the other got all the reranker can give; then the
/// final score orders, then the keys that break a tie.
#[test]
fn after_the_reranker_codes_come_first_then_the_score_then_the_ties() -> TestResult {
    let test_dir = TestDir::new("score-reranked-codes")?;
    let engine = coded(&test_dir)?;
    engine.set_ranking_config(reranking())?;
    engine.set_reranker_for_test(Some(MarkedReranker::new(Some("noted"))));
    let found = ranked(&engine, CODE_QUERY)?;
    assert_eq!(
        found.ranking.rerank,
        RerankOutcome::Applied {
            pairs: 5,
            reduced_by_budget: 0,
            degraded: None
        }
    );
    let order = files_of(&found);
    assert_eq!(order[..2], ["code.txt", "weak.txt"], "{order:?}");
    let at = |file: &str| order.iter().position(|name| name == file).unwrap();
    assert_eq!(at("tie-b.txt"), at("tie-a.txt") + 1, "{order:?}");
    assert_eq!(
        parts_of(&found, "tie-a.txt").0.to_bits(),
        parts_of(&found, "tie-b.txt").0.to_bits()
    );
    assert_eq!(
        found.ranking.score.last().unwrap().emission,
        Emission::Reranked
    );
    engine.shutdown()?;
    Ok(())
}

/// The results and the ranked units, with every bit of their scores.
fn list_of(outcome: &RankedOutcome) -> Result<(String, String), Box<dyn Error>> {
    Ok((
        serde_json::to_string(&outcome.outcome.response.hits)?,
        format!("{:?}", outcome.ranking.hits),
    ))
}

/// SPEC-0010-R91, R48: a reranker that is skipped or that fails leaves the list
/// of `Refined` as it is.
#[test]
fn a_skipped_or_failed_reranker_leaves_the_list_bit_for_bit() -> TestResult {
    let test_dir = TestDir::new("score-reranker-fails")?;
    let engine = coded(&test_dir)?;
    engine.set_ranking_config(RankingConfig::default())?;
    let refined = list_of(&ranked(&engine, CODE_QUERY)?)?;

    engine.set_ranking_config(reranking())?;
    let skipped = ranked(&engine, CODE_QUERY)?;
    assert_eq!(
        skipped.ranking.rerank,
        RerankOutcome::Skipped {
            reason: SkipReason::NoModel
        }
    );
    assert_eq!(list_of(&skipped)?, refined);

    engine.set_reranker_for_test(Some(MarkedReranker::new(None)));
    let failed = ranked(&engine, CODE_QUERY)?;
    assert_eq!(
        failed.ranking.rerank,
        RerankOutcome::Applied {
            pairs: 0,
            reduced_by_budget: 0,
            degraded: Some(DegradeReason::RerankerError)
        }
    );
    assert_eq!(list_of(&failed)?, refined);

    let session = engine.start_search(&request(CODE_QUERY), &SearchSessionOptions::default())?;
    let updates = drain(&session);
    let hits_of = |stage: fn(&SearchUpdate) -> bool| -> Result<String, Box<dyn Error>> {
        let update = updates
            .iter()
            .find(|update| stage(update))
            .ok_or("a list")?;
        Ok(serde_json::to_string(&update.response.hits)?)
    };
    assert_eq!(
        hits_of(|update| update.is_final)?,
        hits_of(|update| update.stage == Emission::Refined)?
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R86, R92: the usual difference of the model is the smallest divisor
/// of the meaning part, in the search that the evaluation runs and in one of the
/// application.
#[test]
fn the_usual_difference_of_the_model_scales_the_meaning() -> TestResult {
    let mut meaning = Vec::new();
    for (name, usual) in [("score-no-usual", None), ("score-usual", Some(1.0))] {
        let test_dir = TestDir::new(name)?;
        let root = write_all(
            &test_dir,
            &[
                ("a.txt", "Budget forecast."),
                ("b.txt", "Budget forecast of the year."),
                ("c.txt", "The budget forecast of a year with many words."),
            ],
        )?;
        let mut embedder = EqualEmbedder::varied(true);
        embedder.2 = usual;
        let engine = Engine::open_with_embedder_for_test(
            EngineConfig {
                data_dir: test_dir.join("data"),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
            Arc::new(embedder),
        )?;
        engine.index_path(&root)?;
        engine.set_ranking_config(RankingConfig::default())?;
        let found = ranked(&engine, "budget forecast")?;
        let list = found.ranking.score.last().unwrap();
        assert_eq!(list.usual_difference, usual);
        let range = list.meaning_list.ok_or("a list by meaning")?;
        let spread = range.highest - range.lowest;
        assert!(spread > 0.0 && spread < 0.5, "{spread}");
        let highest = list.results.iter().map(|r| r.meaning).fold(0.0, f64::max);
        meaning.push((highest, spread));

        let session = engine.start_search(
            &request("budget forecast"),
            &SearchSessionOptions::default(),
        )?;
        let last = drain(&session).pop().ok_or("a list")?;
        assert_eq!(
            serde_json::to_string(&last.response.hits)?,
            serde_json::to_string(&found.outcome.response.hits)?
        );
        engine.shutdown()?;
    }
    let [(without, spread), (with, _)] = meaning[..] else {
        return Err("two engines".into());
    };
    let height = RankingConfig::default().score.meaning_height;
    assert!((without - height).abs() < 1e-9, "{without}");
    assert!((with - height * spread).abs() < 1e-9, "{with}");
    Ok(())
}

/// The names of the results that a replay of `measured` gives under `config`.
fn replayed(measured: &ScoreMeasurement, config: &RankingConfig) -> Vec<String> {
    let order = Replay::new(&measured.input)
        .expect("the parts fit")
        .order(&config.score, None, None)
        .expect("finite");
    let mut names: Vec<String> = order
        .into_iter()
        .map(|document| name_of(&measured.paths[document as usize]))
        .collect();
    names.truncate(10);
    names
}

/// SPEC-0003, step S4.8: the inputs of one search give the order of the engine,
/// also under other settings, and hold no word of the query and no name.
#[test]
fn score_inputs_replay_the_order_of_the_engine() -> TestResult {
    let test_dir = TestDir::new("score-inputs")?;
    let long = passages(&["harbor", "harbor crane", "quarry", "harbor harbor harbor"]);
    let root = write_all(
        &test_dir,
        &[
            ("harbor-crane.txt", "A list of the tools of the yard."),
            ("yard/notes.txt", &long),
            ("survey.txt", "The crane of the harbor, and the harbor."),
            ("invoice 48213.txt", "harbor fee"),
            (
                "copy/survey.txt",
                "The crane of the harbor, and the harbor.",
            ),
            (
                "other.txt",
                "Nothing of this kind, only a much longer text about a garden.",
            ),
        ],
    )?;
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(EqualEmbedder::varied(true)),
    )?;
    engine.index_path(&root)?;

    let mut other = RankingConfig::default();
    other.score.name_weight = 0.0;
    other.score.folder_weight = 40.0;
    other.score.text_power = 1.0;
    other.score.share_min = 0.8;
    other.score.share_max = 0.9;

    let options = SearchOptions {
        mode: SearchMode::Evaluation,
        filters: None,
        telemetry: false,
    };
    for query in [
        "harbor crane",
        "yard 48213 harbor",
        "\"of the harbor\" crane",
    ] {
        engine.set_ranking_config(RankingConfig::default())?;
        let plain = ranked(&engine, query)?;
        let (outcome, measured) = engine.search_score_inputs(&request(query), &options)?;
        assert_eq!(
            files_of(&outcome),
            files_of(&plain),
            "a measurement changes no result: {query}"
        );
        for one in &measured {
            assert_eq!(
                replayed(one, &RankingConfig::default()),
                files_of(&plain),
                "{query}"
            );
            let order: Vec<String> = one
                .order
                .iter()
                .map(|&document| name_of(&one.paths[document as usize]))
                .collect();
            assert_eq!(order, files_of(&plain), "{query}");
            let written = serde_json::to_string(&one.input)?;
            for text in ["harbor", "crane", "yard", "48213", "survey", "notes"] {
                assert!(!written.contains(text), "{text} in {written}");
            }
        }
        engine.set_ranking_config(other.clone())?;
        assert_eq!(
            replayed(&measured[0], &other),
            files_of(&ranked(&engine, query)?),
            "another setting: {query}"
        );
    }

    engine.shutdown()?;
    Ok(())
}

/// ADR-0070: one measurement has the limits of the full text, one has none.
#[test]
fn score_inputs_without_the_limits_count_every_word() -> TestResult {
    let test_dir = TestDir::new("score-inputs-limits")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    for number in 0..1_000 {
        std::fs::write(
            root.join(format!("note-{number:04}.txt")),
            format!("report number {number}"),
        )?;
    }
    std::fs::write(root.join("both.txt"), "atlas report of the coast")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&root)?;
    assert!(engine.wait_for_derived_sets(Duration::from_secs(120))?);
    let options = SearchOptions {
        mode: SearchMode::Evaluation,
        filters: None,
        telemetry: false,
    };
    let (_, [with, without]) = engine.search_score_inputs(&request("atlas report"), &options)?;
    let left_out = |measured: &ScoreMeasurement| {
        measured
            .input
            .concepts
            .iter()
            .filter(|concept| matches!(concept.rarity, Rarity::LeftOut { .. }))
            .count()
    };
    assert!(with.limits && !without.limits);
    assert_eq!((left_out(&with), left_out(&without)), (1, 0));
    engine.shutdown()?;
    Ok(())
}
