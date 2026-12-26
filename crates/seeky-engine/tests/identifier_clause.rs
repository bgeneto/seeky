//! The forms of a code over a real SQLite FTS5 store (SPEC-0010-R83).
//!
//! Hardware-free: the progressive `Engine::search_ranked` path with a synthetic
//! corpus.

#![allow(clippy::unwrap_used)]

mod common;

use common::{TestDir, lexical_engine};
use seeky_core::RankingConfig;
use seeky_engine::{SearchMode, SearchOptions, SearchRequest};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;

type TestResult = Result<(), Box<dyn Error>>;

fn write_file(root: &Path, relative: &str, content: &str) -> Result<PathBuf, Box<dyn Error>> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, content)?;
    Ok(path)
}

fn index_corpus(
    test_dir: &TestDir,
    files: &[(&str, &str)],
) -> Result<seeky_engine::Engine, Box<dyn Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    for (relative, content) in files {
        write_file(&corpus, relative, content)?;
    }
    let engine = lexical_engine(test_dir, Arc::new(common::NoopEvents))?;
    engine.index_path(&corpus)?;
    Ok(engine)
}

fn lexical_only_config() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.candidate.filename = 0;
    config.candidate.dense = 0;
    config.candidate.visual = 0;
    config
}

fn eval_options() -> SearchOptions {
    SearchOptions {
        mode: SearchMode::Evaluation,
        filters: None,
        telemetry: false,
    }
}

fn search_titles(
    engine: &seeky_engine::Engine,
    query: &str,
    limit: usize,
) -> Result<Vec<String>, Box<dyn Error>> {
    let outcome = engine.search_ranked(
        &SearchRequest {
            query: query.to_string(),
            limit: Some(limit),
            utc_offset_minutes: None,
            typing: false,
        },
        &eval_options(),
    )?;
    Ok(outcome
        .outcome
        .response
        .hits
        .into_iter()
        .map(|hit| hit.title)
        .collect())
}

/// SPEC-0010-R83: a code with a part of one letter (`E-3123`) is searched with
/// its parts in a row (`"e 3123"`), so it matches only the adjacent code and
/// never a document that holds `e` and `3123` apart, or another prefix such as
/// `F-3123`.
#[test]
fn single_letter_identifier_phrase_matches_only_the_adjacent_code() -> TestResult {
    let test_dir = TestDir::new("identifier-clause-short-phrase")?;
    let files = [
        (
            "adjacent.txt",
            "Startup diagnostic log reported fault E-3123 on channel beta.",
        ),
        (
            "separated.txt",
            "Nota técnica e relatório 3123 sobre manutenção preventiva.",
        ),
        (
            "wrong-prefix.txt",
            "Startup diagnostic log reported fault F-3123 on channel beta.",
        ),
    ];
    let engine = index_corpus(&test_dir, &files)?;

    engine.set_ranking_config(lexical_only_config())?;
    for query in ["E-3123", "erro E-3123"] {
        assert_eq!(
            search_titles(&engine, query, 10)?,
            vec!["adjacent".to_string()],
            "`{query}` must match only the adjacent code"
        );
    }

    engine.shutdown()?;
    Ok(())
}
