//! Real-FTS5 integration tests for `IdentifierContext` clause modes
//! (SPEC-0010-R70, ADR-0083).
//!
//! Hardware-free: uses a real SQLite FTS5 store through the progressive
//! `Engine::search_ranked` path with explicit `RankingConfig` instances and
//! synthetic corpora.

#![allow(clippy::unwrap_used)]

mod common;

use common::{TestDir, lexical_engine};
use seeky_core::{IdentifierContext, RankingConfig};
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

fn lexical_only_config(mode: IdentifierContext) -> RankingConfig {
    let mut config = RankingConfig::default();
    config.candidate.filename = 0;
    config.candidate.dense = 0;
    config.candidate.visual = 0;
    config.query.identifier_context = mode;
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

/// SPEC-0010-R70: in `Dropped` mode, a query whose label word is in another
/// language (`αριθμός`, `Nummer`) still recalls the exact identifier-bearing
/// document on real FTS5, whereas `Required` filters it out.
#[test]
fn dropped_identifier_context_keeps_recall_for_foreign_label() -> TestResult {
    let test_dir = TestDir::new("identifier-clause-dropped")?;
    let mut files: Vec<(String, String)> = vec![
        (
            "ledger-a.txt".into(),
            "Quarterly settlement statement for invoice reference FR-2024-1242 issued in Lisbon."
                .into(),
        ),
        (
            "ledger-b.txt".into(),
            "Quarterly settlement statement for invoice reference FR-2024-9999 issued in Porto."
                .into(),
        ),
    ];
    for idx in 0..12 {
        files.push((
            format!("filler-{idx:02}.txt"),
            format!("General archive note number {idx} covering routine operations and schedules."),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let engine = index_corpus(&test_dir, &refs)?;

    // As-built `Required`: foreign label words act as a hard AND filter.
    engine.set_ranking_config(lexical_only_config(IdentifierContext::Required))?;
    assert!(
        search_titles(&engine, "αριθμός FR-2024-1242", 10)?.is_empty(),
        "Required filters out unmatched Greek label"
    );
    assert!(
        search_titles(&engine, "Nummer FR-2024-1242", 10)?.is_empty(),
        "Required filters out unmatched German label"
    );

    // `Dropped`: keeps only the identifier tokens so foreign labels never drop recall.
    engine.set_ranking_config(lexical_only_config(IdentifierContext::Dropped))?;
    assert_eq!(
        search_titles(&engine, "αριθμός FR-2024-1242", 10)?,
        vec!["ledger-a".to_string()]
    );
    assert_eq!(
        search_titles(&engine, "Nummer FR-2024-1242", 10)?,
        vec!["ledger-a".to_string()]
    );

    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R70: in `Scored` mode, foreign labels keep full identifier recall,
/// and when multiple documents contain the same identifier, the document that
/// also contains the context word ranks strictly first via BM25.
#[test]
fn scored_identifier_context_keeps_recall_and_ranks_context_bearing_document_first() -> TestResult {
    let test_dir = TestDir::new("identifier-clause-scored")?;
    // Two equal-length documents share the exact identifier `FR-2024-1242`.
    // `a-plain.txt` sorts earlier alphabetically by doc_id/title so tie-breaking
    // would favor it unless BM25 genuinely rewards the context word in `z-context.txt`.
    let mut files: Vec<(String, String)> = vec![
        (
            "a-plain.txt".into(),
            "Archive entry referencing code FR-2024-1242 under standard ledger filing.".into(),
        ),
        (
            "z-context.txt".into(),
            "Archive entry referencing code FR-2024-1242 under penalty addendum clause.".into(),
        ),
    ];
    for idx in 0..16 {
        files.push((
            format!("background-{idx:02}.txt"),
            format!(
                "Standard ledger filing note {idx} covering routine office correspondence and schedules."
            ),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let engine = index_corpus(&test_dir, &refs)?;

    engine.set_ranking_config(lexical_only_config(IdentifierContext::Scored))?;

    // Foreign label: both identifier-bearing documents are still recalled.
    let foreign = search_titles(&engine, "αριθμός FR-2024-1242", 10)?;
    assert_eq!(foreign.len(), 2, "Scored keeps recall for foreign label");
    assert!(foreign.contains(&"a-plain".to_string()));
    assert!(foreign.contains(&"z-context".to_string()));

    // Context-bearing query: both documents are returned, and the one carrying
    // the context word `addendum` ranks strictly first.
    let contextual = search_titles(&engine, "addendum FR-2024-1242", 10)?;
    assert_eq!(
        contextual,
        vec!["z-context".to_string(), "a-plain".to_string()],
        "Scored keeps both matches and ranks the context-bearing document first"
    );

    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R70: a short identifier with a single-letter segment (`E-3123`)
/// becomes an FTS5 phrase (`"e 3123"`) in `Dropped` and `Scored` modes, so it
/// matches only the adjacent code and never a document holding `e` and `3123`
/// apart or a different prefix like `F-3123`.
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

    for mode in [IdentifierContext::Dropped, IdentifierContext::Scored] {
        engine.set_ranking_config(lexical_only_config(mode))?;
        assert_eq!(
            search_titles(&engine, "E-3123", 10)?,
            vec!["adjacent".to_string()],
            "{mode:?} bare E-3123 must match only adjacent code"
        );
        assert_eq!(
            search_titles(&engine, "erro E-3123", 10)?,
            vec!["adjacent".to_string()],
            "{mode:?} contextual E-3123 must match only adjacent code"
        );
    }

    engine.shutdown()?;
    Ok(())
}
