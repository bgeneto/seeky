//! The one relevance score in the search of the engine (SPEC-0010-R84, R86 to
//! R90, R92; ADR-0110), over a real store.
//!
//! Hardware-free: a lexical engine or a fake embedder whose vectors are all
//! equal.

#![allow(clippy::unwrap_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, Modality, ModelRole, Precision,
    ProviderKind, QueryClass, TaggedVector, TextEmbedder,
};
use seeky_engine::{
    Emission, Engine, EngineConfig, RankedOutcome, RankingConfig, SearchMode, SearchOptions,
    SearchPoll, SearchRequest, SearchSession, SearchSessionOptions, SearchUpdate,
};
use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn Error>>;

const DIMENSION: usize = 384;

/// Every text has one vector, so every passage has the same cosine.
struct EqualEmbedder(ActiveModelDescriptor, bool);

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
        Self(descriptor, varied)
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

fn switched_on() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.score.enabled = true;
    config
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

/// SPEC-0010-R87: with the switch off the order is that of before: the fusion
/// puts the file that the names and the text have first, whatever the values of
/// the score are, and the diagnostics have nothing of the score.
#[test]
fn the_switch_off_keeps_the_order_of_today() -> TestResult {
    let test_dir = TestDir::new("score-off")?;
    let engine = lexical(
        &test_dir,
        &[
            ("budget.txt", "A list of things. The budget is one of them."),
            (
                "notes.txt",
                "Budget forecast, budget forecast, budget forecast.",
            ),
        ],
    )?;
    let today = ranked(&engine, "budget forecast")?;
    assert_eq!(files_of(&today), ["budget.txt", "notes.txt"]);
    assert!(today.ranking.score.is_empty());

    let mut config = RankingConfig::default();
    config.score.name_weight = 0.0;
    config.score.text_power = 1.0;
    engine.set_ranking_config(config)?;
    let other_values = ranked(&engine, "budget forecast")?;
    assert_eq!(files_of(&other_values), files_of(&today));
    assert_eq!(other_values.ranking.hits, today.ranking.hits);

    // The same files with the switch on stand the other way round, so that the
    // two orders are told apart.
    engine.set_ranking_config(switched_on())?;
    let score = ranked(&engine, "budget forecast")?;
    assert_eq!(files_of(&score), ["notes.txt", "budget.txt"]);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R87: more passages with less do not add up to a passage with more.
#[test]
fn a_document_is_worth_its_best_candidate() -> TestResult {
    let test_dir = TestDir::new("score-best")?;
    let many = passages(&["atlas", "atlas", "atlas", "atlas", "atlas"]);
    let one = passages(&["atlas budget forecast"]);
    let engine = lexical(&test_dir, &[("many.txt", &many), ("one.txt", &one)])?;
    engine.set_ranking_config(switched_on())?;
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
    engine.set_ranking_config(switched_on())?;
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
            ("atlas.txt", "A short note."),
            ("notes.txt", "Atlas budget, atlas budget, atlas budget."),
            (
                "other.txt",
                "One budget among many other words of this note.",
            ),
        ],
    )?;
    let mut config = switched_on();
    config.rerank.enabled = false;
    engine.set_ranking_config(config.clone())?;
    let mixed = ranked(&engine, "atlas budget")?;
    assert_eq!(mixed.ranking.query_class, QueryClass::Mixed);

    // The same words are a conceptual query now, and every weight of the
    // fusion of before is another one.
    config.query.class_rules.conceptual_min_terms = 2;
    config.fusion.weights.filename = 50.0;
    engine.set_ranking_config(config)?;
    let conceptual = ranked(&engine, "atlas budget")?;
    assert_eq!(conceptual.ranking.query_class, QueryClass::Conceptual);
    assert_eq!(files_of(&conceptual), files_of(&mixed));
    assert_eq!(text_parts(&conceptual), text_parts(&mixed));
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
    engine.set_ranking_config(switched_on())?;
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
    engine.set_ranking_config(switched_on())?;
    let plain = ranked(&engine, "budget forecast")?;
    let with_code = ranked(&engine, "budget forecast zz9999")?;
    assert_eq!(files_of(&plain).len(), 3);
    assert_eq!(text_parts(&with_code), text_parts(&plain));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R88: the cut by text and the cut by name take the files with the
/// code first, so that a small depth does not lose them. With the switch on a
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
        let mut config = switched_on();
        config.candidate.lexical = lexical_depth;
        config.candidate.filename = name_depth;
        engine.set_ranking_config(config)?;
        let found = ranked(&engine, "budget forecast ab1234")?;
        assert_eq!(files_of(&found), [first]);
    }

    engine.set_ranking_config(switched_on())?;
    let all = ranked(&engine, "budget forecast ab1234")?;
    assert_eq!(files_of(&all).len(), 4);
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
    let mut config = switched_on();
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
    let mut config = switched_on();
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
    engine.set_ranking_config(switched_on())?;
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
        let mut config = switched_on();
        change(&mut config);
        let mut base = switched_on();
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
    engine.set_ranking_config(switched_on())?;
    let found = ranked(&engine, "budget forecast ab1234")?;
    let list = found.ranking.score.last().unwrap();
    // A query with a code may stop at `Hybrid`.
    assert_eq!(list.emission, Emission::Hybrid);
    assert!(list.cover > 0.99 && list.cover <= 1.0, "{}", list.cover);
    assert!(
        (list.meaning_share - 0.1).abs() < 0.03,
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

    engine.set_ranking_config(RankingConfig::default())?;
    let off = ranked(&engine, "budget forecast ab1234")?;
    assert!(off.ranking.score.is_empty());
    assert!(!serde_json::to_string(&off.ranking)?.contains("\"score\":["));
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
    let mut config = switched_on();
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
    let mut config = switched_on();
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
    let mut config = switched_on();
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
