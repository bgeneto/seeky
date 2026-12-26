//! What a session says of why each result is there (SPEC-0002-R79), over a
//! real store. Hardware-free: a lexical engine.

#![allow(clippy::unwrap_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_engine::{
    Engine, HitWord, RankingConfig, SearchHit, SearchPoll, SearchRequest, SearchSession,
    SearchSessionOptions, SearchUpdate,
};
use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn Error>>;

/// An engine without a model over `files`, ordered by the score.
fn scored(test_dir: &TestDir, files: &[(&str, &str)]) -> Result<Engine, Box<dyn Error>> {
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    for (relative, content) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, content)?;
    }
    let engine = lexical_engine(test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&root)?;
    engine.set_ranking_config(switched_on())?;
    Ok(engine)
}

fn switched_on() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.score.enabled = true;
    config
}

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

fn session(engine: &Engine, query: &str) -> Result<Vec<SearchUpdate>, Box<dyn Error>> {
    let request = SearchRequest {
        query: query.to_string(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    };
    let session = engine.start_search(&request, &SearchSessionOptions::default())?;
    let updates = drain(&session);
    assert!(updates.last().is_some_and(|update| update.is_final));
    Ok(updates)
}

fn name_of(hit: &SearchHit) -> String {
    Path::new(&hit.path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// The words of the query and whether each was searched in the whole text.
fn words_of(update: &SearchUpdate) -> Vec<(String, bool)> {
    update
        .words
        .as_ref()
        .expect("words")
        .iter()
        .map(|word| (word.word.clone(), word.whole_text))
        .collect()
}

fn index_of(update: &SearchUpdate, file: &str) -> usize {
    update
        .response
        .hits
        .iter()
        .position(|hit| name_of(hit) == file)
        .unwrap_or_else(|| panic!("{file} is not a result"))
}

/// For each word that the file has: its place, then whether the name, the
/// folders, and the text have it.
fn has(update: &SearchUpdate, file: &str) -> Vec<(usize, bool, bool, bool)> {
    let at = index_of(update, file);
    let why = update.why.as_ref().expect("why");
    assert_eq!(
        why.len(),
        update.response.hits.len(),
        "one entry for each hit"
    );
    assert_eq!(why[at].hit_index, at);
    why[at]
        .words
        .iter()
        .map(
            |&HitWord {
                 word,
                 in_name,
                 in_folder,
                 in_text,
             }| (word, in_name, in_folder, in_text),
        )
        .collect()
}

/// SPEC-0002-R79: every update names the words of the query and, for each
/// result, those that its file has in its name, its folders, and its text.
#[test]
fn an_update_says_which_words_a_hit_has() -> TestResult {
    let test_dir = TestDir::new("why-words")?;
    let engine = scored(
        &test_dir,
        &[
            ("gardens/budget.txt", "A forecast of the quarter."),
            ("other.txt", "The budget of the house."),
            ("kitchen.md", "A list of pans."),
        ],
    )?;

    let updates = session(&engine, "Budget gardens forecast zzzzz")?;
    for update in &updates {
        assert_eq!(
            words_of(update),
            [
                ("Budget".to_string(), true),
                ("gardens".to_string(), true),
                ("forecast".to_string(), true),
                ("zzzzz".to_string(), true),
            ]
        );
        assert_eq!(
            has(update, "budget.txt"),
            [
                (0, true, false, false),
                (1, false, true, false),
                (2, false, false, true),
            ]
        );
        assert_eq!(has(update, "other.txt"), [(0, false, false, true)]);
        assert_eq!(update.no_word, update.is_final.then_some(false));
        // The words are text of the query: not in a `Debug` output.
        let shown = format!("{:?}", update.words);
        assert!(
            !shown.contains("gardens") && !shown.contains("Budget"),
            "{shown}"
        );
    }

    // No file has any word.
    let last = session(&engine, "zzzzz qqqqq")?.pop().unwrap();
    assert!(last.response.hits.is_empty());
    assert_eq!(last.no_word, Some(true));
    assert_eq!(last.why.as_deref(), Some(&[][..]));

    // A file has the words, and the filter does not allow it.
    let last = session(&engine, "budget ext:md")?.pop().unwrap();
    assert_eq!(last.no_word, Some(true));
    let last = session(&engine, "budget ext:txt")?.pop().unwrap();
    assert_eq!(last.no_word, Some(false));
    // Files have the words and none has the phrase.
    let last = session(&engine, "\"house budget\"")?.pop().unwrap();
    assert!(last.response.hits.is_empty());
    assert_eq!(last.no_word, Some(false));
    // A query of filters only has no word.
    let last = session(&engine, "ext:txt")?.pop().unwrap();
    assert_eq!(last.words.as_deref(), Some(&[][..]));
    assert_eq!(last.no_word, Some(false));

    // Without the score the fields are not there.
    engine.set_ranking_config(RankingConfig::default())?;
    for update in session(&engine, "budget")? {
        assert_eq!(update.words, None);
        assert_eq!(update.why, None);
        assert_eq!(update.no_word, None);
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R79: a word that the search by text left out, as too common, is
/// looked for in the passage of the result and is not one of the whole text.
#[test]
fn a_word_left_out_is_not_said_of_the_whole_text() -> TestResult {
    let test_dir = TestDir::new("why-left-out")?;
    let numbered: Vec<(String, String)> = (0..1_000)
        .map(|number| {
            (
                format!("note-{number:04}.txt"),
                format!("report number {number}"),
            )
        })
        .chain([("both.txt".into(), "atlas report of the coast".into())])
        .collect();
    let files: Vec<(&str, &str)> = numbered
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let engine = scored(&test_dir, &files)?;
    let last = session(&engine, "atlas report")?.pop().unwrap();
    assert_eq!(
        words_of(&last),
        [("atlas".to_string(), true), ("report".to_string(), false)]
    );
    assert_eq!(
        has(&last, "both.txt"),
        [(0, false, false, true), (1, false, false, true)]
    );
    assert_eq!(last.no_word, Some(false));
    engine.shutdown()?;
    Ok(())
}

/// A paragraph that fills one passage and begins with `words`.
fn paragraph(words: &str) -> String {
    let filler = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod. ";
    format!("{words}. {}", filler.repeat(13))
}

/// SPEC-0002-R79: a file that only its name found shows the passage with the
/// most of the words, the first of equal ones.
#[test]
fn a_hit_by_name_shows_a_passage_with_a_word() -> TestResult {
    let test_dir = TestDir::new("why-passage")?;
    // Far enough apart that no passage has two of them.
    let long = [
        "cover",
        "nothing",
        "orchid alone here",
        "nothing",
        "nothing",
        "orchid tulip second",
        "nothing",
        "nothing",
        "orchid tulip third",
    ]
    .map(paragraph)
    .join("\n\n");
    let engine = scored(
        &test_dir,
        &[
            ("orchid.txt", long.as_str()),
            ("best.txt", "orchid tulip orchid tulip orchid tulip"),
            ("orchid list.txt", "nothing of it"),
        ],
    )?;
    // The search by text has one place, so `orchid.txt` is found by its name.
    let mut config = switched_on();
    config.candidate.lexical = 1;
    engine.set_ranking_config(config)?;

    let updates = session(&engine, "orchid tulip")?;
    assert!(updates.len() > 1, "the first list too");
    for update in &updates {
        let at = index_of(update, "orchid.txt");
        let hit = &update.response.hits[at];
        assert_eq!(hit.matched, ["filename"]);
        assert!(
            hit.snippet.contains("orchid tulip second"),
            "{}",
            hit.snippet
        );
        assert!(hit.start > 0);
        let snippet = update
            .snippets
            .iter()
            .find(|snippet| snippet.hit_index == at)
            .expect("the structured snippet of that passage");
        assert!(!snippet.highlights.is_empty());
        assert_eq!(
            has(update, "orchid.txt"),
            [(0, true, false, true), (1, false, false, true)]
        );
        // A file whose text has no word keeps its first passage.
        let other = &update.response.hits[index_of(update, "orchid list.txt")];
        assert_eq!(other.start, 0);
        assert_eq!(has(update, "orchid list.txt"), [(0, true, false, false)]);
    }
    engine.shutdown()?;
    Ok(())
}
