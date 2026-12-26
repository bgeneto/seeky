//! SPEC-0010-R76, R31, R32 and SPEC-0002-R73: the files with the same text are
//! one result, joined as documents.
//!
//! Hardware-free: a lexical engine and synthetic text files.

#![allow(clippy::unwrap_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_core::{Emission, MetadataFilter, SearchHit, SearchSessionOptions};
use seeky_engine::{Engine, SearchMode, SearchOptions, SearchPoll, SearchRequest};
use std::error::Error;
use std::fs::{File, FileTimes};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

type TestResult = Result<(), Box<dyn Error>>;

const TEXT: &str = "The quarterly needle report lists every contract of the warehouse team.";

/// The files of one test, each with its day of modification.
struct Corpus {
    test_dir: TestDir,
    root: PathBuf,
}

impl Corpus {
    fn new(name: &str) -> Result<Self, Box<dyn Error>> {
        let test_dir = TestDir::new(name)?;
        let root = test_dir.join("corpus");
        std::fs::create_dir_all(&root)?;
        Ok(Self { test_dir, root })
    }

    /// Write a file that was modified on day `day`.
    fn file(&self, relative: &str, text: &str, day: u64) -> TestResult {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, text)?;
        let modified = UNIX_EPOCH + Duration::from_secs(1_600_000_000 + day * 86_400);
        File::options()
            .write(true)
            .open(&path)?
            .set_times(FileTimes::new().set_modified(modified))?;
        Ok(())
    }

    fn index(&self) -> Result<Engine, Box<dyn Error>> {
        let engine = lexical_engine(&self.test_dir, Arc::new(NoopEvents))?;
        engine.index_path(&self.root)?;
        Ok(engine)
    }
}

fn request(query: &str) -> SearchRequest {
    SearchRequest {
        query: query.to_string(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    }
}

/// The path of a hit below the corpus, with `/`.
fn below_corpus(path: &str) -> String {
    let path = path.replace('\\', "/");
    path.rsplit_once("/corpus/")
        .map_or_else(|| path.clone(), |(_, below)| below.to_string())
}

fn paths(hits: &[SearchHit]) -> Vec<String> {
    hits.iter().map(|hit| below_corpus(&hit.path)).collect()
}

fn copy_paths(hit: &SearchHit) -> Vec<String> {
    hit.copies.as_ref().map_or_else(Vec::new, |copies| {
        copies
            .files
            .iter()
            .map(|file| below_corpus(&file.path))
            .collect()
    })
}

fn count(hit: &SearchHit) -> usize {
    hit.copies.as_ref().map_or(0, |copies| copies.count)
}

#[test]
fn the_newest_copy_is_shown() -> TestResult {
    // SPEC-0010-R76: the copy that was indexed first is not the one shown.
    let corpus = Corpus::new("copies-newest")?;
    corpus.file("a/report.txt", TEXT, 1)?;
    corpus.file("b/report.txt", TEXT, 3)?;
    corpus.file("c/report.txt", TEXT, 2)?;
    let engine = corpus.index()?;

    let hits = engine.search(&request("needle"))?.hits;

    assert_eq!(paths(&hits), ["b/report.txt"]);
    assert_eq!(count(&hits[0]), 2);
    Ok(())
}

#[test]
fn the_copy_whose_name_was_searched_is_shown() -> TestResult {
    // SPEC-0010-R76: the score of the name stands before the date.
    let corpus = Corpus::new("copies-name")?;
    corpus.file("signed/supplier agreement.txt", TEXT, 1)?;
    corpus.file("draft/untitled.txt", TEXT, 9)?;
    let engine = corpus.index()?;

    let by_name = engine.search(&request("needle supplier agreement"))?.hits;
    let by_text = engine.search(&request("needle warehouse"))?.hits;

    assert_eq!(paths(&by_name), ["signed/supplier agreement.txt"]);
    assert_eq!(paths(&by_text), ["draft/untitled.txt"]);
    Ok(())
}

#[test]
fn a_copy_outside_the_filter_is_neither_shown_nor_counted() -> TestResult {
    // SPEC-0010-R76: the typed filter and that of the request.
    let corpus = Corpus::new("copies-filter")?;
    corpus.file("a/report.txt", TEXT, 1)?;
    corpus.file("b/report.txt", TEXT, 2)?;
    corpus.file("c/report.md", TEXT, 9)?;
    let engine = corpus.index()?;

    let typed = engine.search(&request("needle ext:txt"))?.hits;
    let options = SearchOptions {
        mode: SearchMode::Evaluation,
        filters: Some(MetadataFilter {
            extensions: vec!["txt".to_string()],
            ..MetadataFilter::default()
        }),
        telemetry: false,
    };
    let requested = engine
        .search_with(&request("needle"), &options)?
        .response
        .hits;

    for hits in [typed, requested] {
        assert_eq!(paths(&hits), ["b/report.txt"]);
        assert_eq!(count(&hits[0]), 1);
        assert_eq!(copy_paths(&hits[0]), ["a/report.txt"]);
    }
    Ok(())
}

/// A first passage that two documents share, with `word` at its start so that no
/// later passage repeats it.
fn shared_page(word: &str) -> String {
    format!(
        "The {word} clause opens the agreement. {}",
        "Both parties keep the general terms of the framework. ".repeat(24)
    )
}

#[test]
fn two_documents_with_one_equal_page_are_two_results() -> TestResult {
    // SPEC-0010-R31, R76: passages of different documents are never joined.
    let corpus = Corpus::new("copies-equal-page")?;
    let page = shared_page("zebra");
    let first = "The first tenant rents the ground floor for ten years. ".repeat(12);
    let second = "The second tenant leases the roof terrace for one summer. ".repeat(12);
    corpus.file("first.txt", &format!("{page}{first}"), 1)?;
    corpus.file("second.txt", &format!("{page}{second}"), 2)?;
    let engine = corpus.index()?;

    let hits = engine.search(&request("zebra"))?.hits;

    let mut found = paths(&hits);
    found.sort();
    assert_eq!(found, ["first.txt", "second.txt"]);
    assert!(hits.iter().all(|hit| hit.copies.is_none()));
    Ok(())
}

#[test]
fn a_hit_names_its_copies() -> TestResult {
    // SPEC-0002-R73: the others, the best first, each with its ID and path.
    let corpus = Corpus::new("copies-named")?;
    corpus.file("a/report.txt", TEXT, 1)?;
    corpus.file("b/report.txt", TEXT, 2)?;
    corpus.file("z/report.txt", TEXT, 3)?;
    corpus.file(
        "alone.txt",
        "One needle that no other file holds in this folder.",
        1,
    )?;
    let engine = corpus.index()?;

    let hits = engine.search(&request("needle"))?.hits;

    let report = hits.iter().find(|hit| hit.title == "report").unwrap();
    assert_eq!(below_corpus(&report.path), "z/report.txt");
    assert_eq!(count(report), 2);
    assert_eq!(copy_paths(report), ["b/report.txt", "a/report.txt"]);
    let copies = &report.copies.as_ref().unwrap().files;
    // The same form as the fields of a hit.
    assert_eq!(
        copies[0].path,
        report.path.replace(
            &format!("z{}report", std::path::MAIN_SEPARATOR),
            &format!("b{}report", std::path::MAIN_SEPARATOR)
        )
    );
    assert!(copies.iter().all(|copy| !copy.doc_id.is_empty()));
    assert_ne!(copies[0].doc_id, copies[1].doc_id);
    assert!(copies.iter().all(|copy| copy.doc_id != report.doc_id));
    let alone = hits.iter().find(|hit| hit.title == "alone").unwrap();
    assert!(alone.copies.is_none());
    Ok(())
}

#[test]
fn more_than_twenty_copies_are_counted_and_twenty_are_named() -> TestResult {
    // SPEC-0002-R73
    let corpus = Corpus::new("copies-many")?;
    for folder in 0..23 {
        corpus.file(&format!("f{folder:02}/report.txt"), TEXT, folder)?;
    }
    let engine = corpus.index()?;

    let hits = engine.search(&request("needle"))?.hits;

    assert_eq!(paths(&hits), ["f22/report.txt"]);
    assert_eq!(count(&hits[0]), 22);
    let named = copy_paths(&hits[0]);
    assert_eq!(named.len(), 20);
    assert_eq!(named[0], "f21/report.txt");
    assert_eq!(named[19], "f02/report.txt");
    Ok(())
}

#[test]
fn copies_do_not_make_a_text_repeated() -> TestResult {
    // SPEC-0010-R32: one document in nine folders is one document. The rule
    // starts at eight.
    let options = SearchOptions {
        mode: SearchMode::Evaluation,
        filters: None,
        telemetry: false,
    };
    let copied = Corpus::new("copies-repeated")?;
    let repeated = Corpus::new("copies-repeated-control")?;
    let page = shared_page("zebra");
    for folder in 0..9 {
        copied.file(&format!("f{folder}/report.txt"), TEXT, folder)?;
        let tail = format!("Tenant number {folder} signs below. ").repeat(12);
        repeated.file(&format!("f{folder}.txt"), &format!("{page}{tail}"), folder)?;
    }

    let report = |engine: &Engine, query: &str| -> Result<usize, Box<dyn Error>> {
        let ranked = engine.search_ranked(&request(query), &options)?;
        Ok(ranked.ranking.dedupe.unwrap().boilerplate_down_weighted)
    };

    assert_eq!(report(&copied.index()?, "needle")?, 0);
    // The rule still holds for nine documents with one equal page.
    assert_eq!(report(&repeated.index()?, "zebra")?, 9);
    Ok(())
}

#[test]
fn the_shown_copy_is_the_same_in_every_emission() -> TestResult {
    // SPEC-0010-R76: `Instant` does not join; every later emission shows the
    // same member, and the blocking search too.
    let corpus = Corpus::new("copies-session")?;
    corpus.file("a/report.txt", TEXT, 1)?;
    corpus.file("b/report.txt", TEXT, 3)?;
    corpus.file("c/report.txt", TEXT, 2)?;
    let engine = corpus.index()?;

    let session = engine.start_search(&request("needle"), &SearchSessionOptions::default())?;
    let mut updates = Vec::new();
    loop {
        match session.next_timeout(Duration::from_secs(20)) {
            SearchPoll::Update(update) => updates.push(*update),
            SearchPoll::Finished(_) => break,
            SearchPoll::Timeout => panic!("the session did not end"),
        }
    }

    assert_eq!(updates[0].stage, Emission::Instant);
    assert_eq!(updates[0].response.hits.len(), 3);
    assert!(updates.len() > 1);
    for update in &updates[1..] {
        assert_eq!(paths(&update.response.hits), ["b/report.txt"]);
        assert_eq!(count(&update.response.hits[0]), 2);
    }
    let blocking = engine.search(&request("needle"))?.hits;
    assert_eq!(paths(&blocking), ["b/report.txt"]);
    Ok(())
}

#[test]
fn a_file_without_text_is_never_joined() -> TestResult {
    // SPEC-0010-R76: a file without text has no identity.
    let corpus = Corpus::new("copies-empty")?;
    corpus.file("a/ledger.txt", "", 1)?;
    corpus.file("b/ledger.txt", "", 2)?;
    let engine = corpus.index()?;

    let hits = engine.search(&request("ledger"))?.hits;

    let mut found = paths(&hits);
    found.sort();
    assert_eq!(found, ["a/ledger.txt", "b/ledger.txt"]);
    assert!(hits.iter().all(|hit| hit.copies.is_none()));
    Ok(())
}
