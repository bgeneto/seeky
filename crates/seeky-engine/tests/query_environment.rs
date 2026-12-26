//! SPEC-0010-R13 to R22 acceptance for the query environment the engine
//! supplies (WP-4.2; audit B2).
//!
//! `seeky-search` reads no ambient state: the analyzer takes a caller-supplied
//! [`QueryEnvironment`] with the UTC instant, the extension registry, and the
//! folders that `in:` can name. These tests prove the engine resolves all three from its
//! own sources — the clock seam (R18), the extensions the index actually holds
//! (R16), and the folders of the index for `in:` (R74) — and passes the
//! environment at both call sites, [`Engine::search_ranked`] and the
//! progressive session path.
//!
//! Hardware-free: lexical engines, synthetic corpora, and a `FakeClock`; no
//! model, no PDFium, no network, no wall clock. `ext:pdf` cannot be exercised
//! here because PDF extraction needs PDFium (SPEC-0008, `hw-tests`), so the
//! `ext:` assertions filter the plain-text formats the lexical engine indexes;
//! the predicate path (`MetadataFilter.extensions` → store filter) is exactly
//! the one `ext:pdf` takes.

#![allow(clippy::unwrap_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_core::{FilenameScoring, FilterKind, QueryClass, QueryRule, RankingConfig};
use seeky_engine::indexing::{Clock, FakeClock};
use seeky_engine::{
    Engine, EngineError, FolderFilter, MetadataFilter, RankedOutcome, SearchMode, SearchOptions,
    SearchPoll, SearchRequest, SearchSession, SearchSessionOptions, SearchUpdate,
};
use std::error::Error;
use std::fs::FileTimes;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

type TestResult = Result<(), Box<dyn Error>>;

const NEEDLE: &str =
    "The needle appears in every document of this corpus so lexical retrieval can find it. ";

/// 2026-05-14T12:00:00Z in milliseconds: the one instant the relative-date
/// tests resolve against, so `yesterday` and `today` never depend on the day
/// the suite runs.
const NOW_MS: i64 = 1_778_760_000_000;
/// 2026-05-13T12:00:00Z in whole seconds: inside `yesterday` when the clock
/// reads [`NOW_MS`].
const YESTERDAY_SECS: u64 = 1_778_673_600;
/// 2026-05-14T09:00:00Z in whole seconds: `today` for [`NOW_MS`], so the same
/// file is outside `yesterday` and inside it one day later.
const TODAY_SECS: u64 = 1_778_749_200;
/// One UTC day in milliseconds.
const ONE_DAY_MS: i64 = 86_400_000;

fn write(
    root: &Path,
    relative: &str,
    content: &str,
    modified: u64,
) -> Result<PathBuf, Box<dyn Error>> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, content)?;
    let file = std::fs::OpenOptions::new().write(true).open(&path)?;
    file.set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(modified)))?;
    Ok(path)
}

/// A lexical engine whose analyzer clock is the caller's fake (R18).
fn engine_at(test_dir: &TestDir, clock: &Arc<FakeClock>) -> Result<Engine, Box<dyn Error>> {
    let engine = lexical_engine(test_dir, Arc::new(NoopEvents))?;
    let clock: Arc<dyn Clock> = clock.clone();
    engine.set_clock_for_test(clock);
    Ok(engine)
}

fn eval_request(query: &str, limit: usize) -> SearchRequest {
    SearchRequest {
        query: query.to_string(),
        limit: Some(limit),
        utc_offset_minutes: None,
        typing: false,
    }
}

fn eval_options() -> SearchOptions {
    SearchOptions {
        mode: SearchMode::Evaluation,
        filters: None,
        telemetry: false,
    }
}

fn ranked(engine: &Engine, query: &str) -> Result<RankedOutcome, Box<dyn Error>> {
    Ok(engine.search_ranked(&eval_request(query, 10), &eval_options())?)
}

/// The absolute paths the ranked outcome returned, sorted for set comparison.
fn paths(outcome: &RankedOutcome) -> Vec<String> {
    let mut paths: Vec<String> = outcome
        .outcome
        .response
        .hits
        .iter()
        .map(|hit| hit.path.clone())
        .collect();
    paths.sort();
    paths
}

/// Every observation of one analysis pass, as one comparable string: the
/// class, the budget, the rules that fired, the emphasis, the filter report,
/// and the ranked hits with their scores. R18 asserts two passes agree on all
/// of it; nothing here is query text.
fn analysis_fingerprint(outcome: &RankedOutcome) -> String {
    let ranking = &outcome.ranking;
    let mut fingerprint = format!(
        "class={:?} budget={:?} rules={:?} emphasis={:?} filter={:?}",
        ranking.query_class,
        ranking.stage_budget,
        ranking.query_rules,
        ranking.query_emphasis,
        outcome.outcome.filter,
    );
    for hit in &outcome.outcome.response.hits {
        fingerprint.push_str(&format!("|{}={}", hit.path, hit.score));
    }
    fingerprint
}

/// SPEC-0010-R16, R17: `ext:` reaches a `MetadataFilter` and the pipeline
/// returns only files of that extension. The corpus holds three plain-text
/// formats so the extension is the only difference between the candidates.
#[test]
fn ext_filter_returns_only_the_matching_extension() -> TestResult {
    let test_dir = TestDir::new("query-env-ext")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(&corpus, "notes.txt", &format!("{NEEDLE}notes"), TODAY_SECS)?;
    write(&corpus, "memo.txt", &format!("{NEEDLE}memo"), TODAY_SECS)?;
    write(&corpus, "plan.md", &format!("{NEEDLE}plan"), TODAY_SECS)?;
    write(&corpus, "run.log", &format!("{NEEDLE}run"), TODAY_SECS)?;
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    engine.index_path(&corpus)?;

    // The unfiltered query sees all four files, so the filter is the only
    // reason a hit disappears.
    let all = ranked(&engine, "needle")?;
    assert_eq!(
        all.outcome.response.hits.len(),
        4,
        "corpus is not complete: {:?}",
        paths(&all)
    );

    let filtered = ranked(&engine, "needle ext:txt")?;
    let mut exts: Vec<&str> = filtered
        .outcome
        .response
        .hits
        .iter()
        .map(|hit| hit.ext.as_str())
        .collect();
    exts.sort_unstable();
    assert_eq!(exts, vec!["txt", "txt"], "ext:txt returned {exts:?}");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R17, R74: `in:` takes the name of a folder under every registered
/// root, without regard to case and accents. Together with `ext:` and the
/// filter of the request it is one set of files, in every emission.
#[test]
fn in_takes_the_name_of_a_folder_in_every_emission() -> TestResult {
    let test_dir = TestDir::new("query-env-in")?;
    let alpha = test_dir.join("alpha");
    let beta = test_dir.join("beta");
    std::fs::create_dir_all(&alpha)?;
    std::fs::create_dir_all(&beta)?;
    for (root, relative) in [
        (&alpha, "top.txt"),
        (&alpha, "Relat\u{f3}rios/q1.txt"),
        (&alpha, "relatorios-antigos/q0.txt"),
        (&beta, "notes.txt"),
        (&beta, "x/relatorios/q2.txt"),
        (&beta, "x/relatorios/q3.md"),
    ] {
        write(root, relative, &format!("{NEEDLE}{relative}"), TODAY_SECS)?;
    }
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    engine.index_path(&alpha)?;
    engine.index_path(&beta)?;
    let roots = engine.list_roots()?;
    let beta_root = roots
        .iter()
        .find(|root| root.path.ends_with("beta"))
        .ok_or("beta root missing")?;
    let screen = MetadataFilter {
        folder: Some(FolderFilter {
            root_id: beta_root.id.as_str().into(),
            relative_prefix: "x/".into(),
        }),
        ..MetadataFilter::default()
    };

    let cases: [(&str, Option<&MetadataFilter>, &[&str]); 7] = [
        ("needle in:RELATORIOS", None, &["q1.txt", "q2.txt", "q3.md"]),
        ("needle in:alpha", None, &["q0.txt", "q1.txt", "top.txt"]),
        ("needle in:alpha/relat\u{f3}rios", None, &["q1.txt"]),
        ("needle in:beta/x/relatorios", None, &["q2.txt", "q3.md"]),
        ("needle in:relatorios ext:txt", None, &["q1.txt", "q2.txt"]),
        ("needle in:relatorios", Some(&screen), &["q2.txt", "q3.md"]),
        ("needle in:relatorios ext:txt", Some(&screen), &["q2.txt"]),
    ];
    for (query, filters, expected) in cases {
        let request = SearchRequest {
            query: query.to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        };
        let options = SearchOptions {
            filters: filters.cloned(),
            ..eval_options()
        };
        let blocking = engine.search_with(&request, &options)?;
        assert_eq!(
            names(blocking.response.hits.into_iter().map(|hit| hit.path)),
            expected,
            "{query}"
        );
        let session = engine.start_search(
            &request,
            &SearchSessionOptions {
                search: options,
                ..SearchSessionOptions::default()
            },
        )?;
        let (updates, ()) = drain(&session);
        assert!(updates.len() > 1, "{query}: {} emissions", updates.len());
        for update in updates {
            assert_eq!(
                names(update.response.hits.into_iter().map(|hit| hit.path)),
                expected,
                "{query} at {:?}",
                update.stage
            );
        }
    }
    // No folder has this name, so the words are text and filter nothing.
    let unknown = ranked(&engine, "needle in:invoices")?;
    assert!(unknown.outcome.filter.is_none());
    assert_eq!(unknown.outcome.response.hits.len(), 6);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0002-R77
#[test]
fn an_update_names_the_typed_filters() -> TestResult {
    let test_dir = TestDir::new("query-env-typed")?;
    let corpus = test_dir.join("corpus");
    write(&corpus, "old notes/a.txt", NEEDLE, YESTERDAY_SECS)?;
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    engine.index_path(&corpus)?;
    let updates = |query: &str| -> Result<Vec<SearchUpdate>, Box<dyn Error>> {
        let request = SearchRequest {
            utc_offset_minutes: Some(-180),
            ..eval_request(query, 10)
        };
        let session = engine.start_search(&request, &SearchSessionOptions::default())?;
        Ok(drain(&session).0)
    };

    // Every update says it, with offsets into the query as it was sent.
    let query = "ext:txt  agulha\u{301} needle in:\"Old Notes\" yesterday";
    let named = updates(query)?;
    assert!(named.len() > 1);
    for update in &named {
        let wire = serde_json::to_value(update)?;
        let at = |piece: &str| {
            let start = query.find(piece).unwrap_or_default();
            (start, start + piece.len())
        };
        let entry = |kind: &str, value: &str, (start, end): (usize, usize)| {
            serde_json::json!({
                "kind": kind, "value": value, "start_utf8": start, "end_utf8": end,
            })
        };
        let mut date = entry("modified", "yesterday", at("yesterday"));
        // 13 May 2026, three hours west of UTC.
        date["after_ns"] = 1_778_641_200_000_000_000_i64.into();
        date["before_ns"] = 1_778_727_600_000_000_000_i64.into();
        assert_eq!(
            wire["typed_filters"],
            serde_json::json!([
                entry("extension", "txt", at("ext:txt")),
                entry("folder", "Old Notes", at("in:\"Old Notes\"")),
                date,
            ]),
            "{:?}",
            update.stage
        );
    }

    for update in updates("needle")? {
        assert_eq!(
            serde_json::to_value(&update)?["typed_filters"],
            serde_json::json!([])
        );
    }
    Ok(())
}

/// SPEC-0010-R18: a relative date resolves against the instant the engine
/// supplies, on both sides of one file's timestamp: `yesterday` matches the
/// file the day before the clock reads, and the day after it does not.
#[test]
fn relative_date_resolves_against_the_supplied_now() -> TestResult {
    let test_dir = TestDir::new("query-env-relative")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(&corpus, "old.txt", &format!("{NEEDLE}old"), YESTERDAY_SECS)?;
    write(&corpus, "new.txt", &format!("{NEEDLE}new"), TODAY_SECS)?;
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    engine.index_path(&corpus)?;

    let before = paths(&ranked(&engine, "needle yesterday")?);
    assert_eq!(before.len(), 1, "yesterday returned {before:?}");
    assert!(
        before[0].contains("old.txt"),
        "yesterday returned {before:?}"
    );

    // One day later the same expression must move with the clock: the file it
    // matched is now two days old and the file it skipped is one day old.
    clock.advance(ONE_DAY_MS);
    let after = paths(&ranked(&engine, "needle yesterday")?);
    assert_eq!(after.len(), 1, "yesterday returned {after:?}");
    assert!(after[0].contains("new.txt"), "yesterday returned {after:?}");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R18 (determinism, with R7): the same query with the same supplied
/// instant yields the identical analysis and the identical ranked output, so
/// nothing on the path reads the wall clock.
#[test]
fn analysis_is_identical_twice_with_a_fixed_clock() -> TestResult {
    let test_dir = TestDir::new("query-env-deterministic")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    for index in 0..4 {
        write(
            &corpus,
            &format!("doc-{index}.txt"),
            &format!("{NEEDLE}body {index}"),
            YESTERDAY_SECS + u64::try_from(index)? * 60,
        )?;
    }
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    engine.index_path(&corpus)?;

    let first_outcome = ranked(&engine, "needle last 7 days")?;
    // The relative expression must actually resolve against the supplied
    // instant, or `last 7 days` is literal text and nothing is being compared.
    let report = first_outcome
        .outcome
        .filter
        .as_ref()
        .ok_or("the relative date did not become a filter")?;
    assert!(
        report
            .applications
            .iter()
            .any(|application| application.kind == FilterKind::Modified),
        "the relative date did not apply a modified predicate: {report:?}"
    );
    let first = analysis_fingerprint(&first_outcome);
    let second = analysis_fingerprint(&ranked(&engine, "needle last 7 days")?);
    assert_eq!(first, second, "the analysis is not deterministic");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R21: a malformed filter value stays literal query text, so a typo
/// never filters a search and never fails it.
#[test]
fn a_typo_in_a_filter_stays_literal_text() -> TestResult {
    let test_dir = TestDir::new("query-env-typo")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(&corpus, "a.txt", &format!("{NEEDLE}a"), TODAY_SECS)?;
    write(&corpus, "b.txt", &format!("{NEEDLE}b"), TODAY_SECS)?;
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    // `in:../outside` stays literal text, contains `/`, and therefore triggers
    // `IdentifierPath`; this test predates ADR-0083's `Scored` filename default
    // (which excludes absolute path components) and relies on the legacy
    // `Substring` filename mode to return both corpus files when lexical
    // requires `"in" AND "outside"`.
    let legacy = RankingConfig {
        filename_scoring: FilenameScoring::Substring,
        ..RankingConfig::default()
    };
    engine.set_ranking_config(legacy)?;
    engine.index_path(&corpus)?;

    let plain = paths(&ranked(&engine, "needle")?);
    assert_eq!(plain.len(), 2);
    // `ext:pdf!` is not a valid extension value and `in:../outside` escapes the
    // root: both must stay text, and both must leave the result set alone.
    for query in ["needle ext:pdf!", "needle in:../outside"] {
        let outcome = ranked(&engine, query)?;
        assert_eq!(
            paths(&outcome),
            plain,
            "{query} was treated as a filter instead of literal text"
        );
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R16, R19: the extension registry is what the index holds, never a
/// hardcoded list (P8): a `.md` token is filename-like in a corpus with
/// Markdown files and is not in a corpus without them.
#[test]
fn extension_registry_comes_from_the_index() -> TestResult {
    let test_dir = TestDir::new("query-env-registry")?;
    let with_markdown = test_dir.join("with-markdown");
    let without_markdown = test_dir.join("without-markdown");
    std::fs::create_dir_all(&with_markdown)?;
    std::fs::create_dir_all(&without_markdown)?;
    write(
        &with_markdown,
        "notes.md",
        &format!("{NEEDLE}md"),
        TODAY_SECS,
    )?;
    write(
        &without_markdown,
        "notes.txt",
        &format!("{NEEDLE}txt"),
        TODAY_SECS,
    )?;
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    engine.index_path(&with_markdown)?;
    engine.index_path(&without_markdown)?;

    let known = ranked(&engine, "notes.md")?;
    assert!(
        known
            .ranking
            .query_rules
            .contains(&QueryRule::FilenameExtension),
        "an indexed extension is not filename-like: {:?}",
        known.ranking.query_rules
    );
    assert_eq!(known.ranking.query_class, QueryClass::Navigational);
    engine.shutdown()?;

    // The same query over an index that holds no Markdown is not filename-like.
    let other_dir = TestDir::new("query-env-registry-cold")?;
    let plain = other_dir.join("corpus");
    std::fs::create_dir_all(&plain)?;
    write(&plain, "notes.txt", &format!("{NEEDLE}txt"), TODAY_SECS)?;
    let cold_clock = Arc::new(FakeClock::new(NOW_MS));
    let cold = engine_at(&other_dir, &cold_clock)?;
    cold.index_path(&plain)?;
    let unknown = ranked(&cold, "notes.md")?;
    assert!(
        !unknown
            .ranking
            .query_rules
            .contains(&QueryRule::FilenameExtension),
        "an extension the index does not hold was recognized: {:?}",
        unknown.ranking.query_rules
    );
    cold.shutdown()?;
    Ok(())
}

/// SPEC-0010-R18, R21: an empty index supplies an empty environment — no
/// instant problem, no extension, no root — and the search still succeeds.
#[test]
fn empty_index_supplies_an_empty_environment_without_error() -> TestResult {
    let test_dir = TestDir::new("query-env-empty")?;
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    assert!(engine.list_roots()?.is_empty(), "the index is not empty");

    let outcome = ranked(&engine, "needle ext:pdf in:anything yesterday")?;
    assert!(
        outcome.outcome.response.hits.is_empty(),
        "an empty index returned hits"
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R18: the progressive session path supplies the same environment as
/// the blocking evaluation path, so a session resolves a relative date against
/// the engine's clock instead of leaving it literal text.
#[test]
fn progressive_session_supplies_the_query_environment() -> TestResult {
    let test_dir = TestDir::new("query-env-session")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(&corpus, "one.txt", &format!("{NEEDLE}old"), YESTERDAY_SECS)?;
    write(&corpus, "two.md", &format!("{NEEDLE}new"), TODAY_SECS)?;
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    engine.index_path(&corpus)?;

    let request = SearchRequest {
        query: "needle yesterday".to_string(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    };
    let session = engine.start_search(&request, &SearchSessionOptions::default())?;
    let (updates, _outcome) = drain(&session);
    let final_update = updates
        .iter()
        .find(|update| update.is_final)
        .ok_or("the session delivered no final emission")?;
    let seen: Vec<&str> = final_update
        .response
        .hits
        .iter()
        .map(|hit| hit.path.as_str())
        .collect();
    assert_eq!(
        seen.len(),
        1,
        "the session did not resolve `yesterday`: {seen:?}"
    );
    assert!(
        seen[0].contains("one.txt"),
        "the session returned the wrong document: {seen:?}"
    );
    engine.shutdown()?;
    Ok(())
}

/// 2026-05-14T01:00:00Z in milliseconds: 22:00 on 13 May three hours west of
/// UTC.
const LATE_EVENING_MS: i64 = 1_778_720_400_000;
/// 2026-05-14T00:30:00Z in whole seconds: 14 May in UTC, 13 May three hours
/// west of it.
const PAST_UTC_MIDNIGHT_SECS: u64 = 1_778_718_600;

/// The file names of the hits, sorted for set comparison.
fn names(paths: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = paths
        .into_iter()
        .filter_map(|path| {
            Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    names
}

/// SPEC-0002-R72, SPEC-0010-R72: the day of `today` is the caller's on the
/// blocking search, the ranked search, and a session.
#[test]
fn the_offset_of_the_request_reaches_the_analyzer_on_every_entry_point() -> TestResult {
    let test_dir = TestDir::new("query-env-offset")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    // Noon on 13 May: yesterday in UTC, today for the person in the west.
    write(
        &corpus,
        "noon.txt",
        &format!("{NEEDLE}noon"),
        YESTERDAY_SECS,
    )?;
    write(
        &corpus,
        "night.txt",
        &format!("{NEEDLE}night"),
        PAST_UTC_MIDNIGHT_SECS,
    )?;
    let clock = Arc::new(FakeClock::new(LATE_EVENING_MS));
    let engine = engine_at(&test_dir, &clock)?;
    engine.index_path(&corpus)?;

    for (utc_offset_minutes, expected) in [
        (Some(-180), &["night.txt", "noon.txt"][..]),
        (None, &["night.txt"][..]),
    ] {
        let request = SearchRequest {
            query: "needle today".to_string(),
            limit: Some(10),
            utc_offset_minutes,
            typing: false,
        };
        let blocking = engine.search(&request)?;
        assert_eq!(
            names(blocking.hits.into_iter().map(|hit| hit.path)),
            expected,
            "search at {utc_offset_minutes:?}"
        );
        let ranked = engine.search_ranked(&request, &eval_options())?;
        assert_eq!(
            names(paths(&ranked)),
            expected,
            "search_ranked at {utc_offset_minutes:?}"
        );
        let session = engine.start_search(&request, &SearchSessionOptions::default())?;
        let (updates, _) = drain(&session);
        let last = updates
            .into_iter()
            .find(|update| update.is_final)
            .ok_or("the session delivered no final emission")?;
        assert_eq!(
            names(last.response.hits.into_iter().map(|hit| hit.path)),
            expected,
            "session at {utc_offset_minutes:?}"
        );
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R72: no place is more than a day from UTC.
#[test]
fn an_offset_beyond_a_day_is_invalid() -> TestResult {
    let test_dir = TestDir::new("query-env-offset-bound")?;
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    let request = |utc_offset_minutes: i32| SearchRequest {
        query: "needle".to_string(),
        limit: Some(10),
        utc_offset_minutes: Some(utc_offset_minutes),
        typing: false,
    };

    for offset in [1_441, -1_441, i32::MAX, i32::MIN] {
        let request = request(offset);
        for error in [
            engine.search(&request).err(),
            engine.search_ranked(&request, &eval_options()).err(),
            engine
                .start_search(&request, &SearchSessionOptions::default())
                .err(),
        ] {
            assert!(
                matches!(error, Some(EngineError::InvalidInput(_))),
                "{offset}: {error:?}"
            );
        }
    }
    for offset in [1_440, -1_440, 0] {
        engine.search(&request(offset))?;
    }
    engine.shutdown()?;
    Ok(())
}

/// Drain one session to its terminal outcome with a bounded wait per step; no
/// test sleeps to synchronize.
fn drain(session: &SearchSession) -> (Vec<SearchUpdate>, ()) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut updates = Vec::new();
    loop {
        assert!(
            Instant::now() < deadline,
            "the session did not finish in time"
        );
        match session.next_timeout(Duration::from_millis(50)) {
            SearchPoll::Update(update) => updates.push(*update),
            SearchPoll::Timeout => {}
            SearchPoll::Finished(_) => return (updates, ()),
        }
    }
}

/// A corpus in which one file answers the two queries of the tests below.
fn rent_corpus(test_dir: &TestDir) -> Result<Engine, Box<dyn Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(
        &corpus,
        "lease.txt",
        "O contrato de aluguel deste ano.",
        TODAY_SECS,
    )?;
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(test_dir, &clock)?;
    engine.index_path(&corpus)?;
    Ok(engine)
}

fn session_updates(
    engine: &Engine,
    query: &str,
    typing: bool,
) -> Result<Vec<SearchUpdate>, Box<dyn Error>> {
    let request = SearchRequest {
        typing,
        ..eval_request(query, 10)
    };
    let session = engine.start_search(&request, &SearchSessionOptions::default())?;
    Ok(drain(&session).0)
}

/// SPEC-0002-R76: every update says which words to mark, as folded text.
#[test]
fn an_update_carries_the_words_to_mark() -> TestResult {
    let test_dir = TestDir::new("query-env-marks")?;
    let engine = rent_corpus(&test_dir)?;

    let updates = session_updates(&engine, "Contratos do aluguel garagem", false)?;
    assert!(updates.iter().any(|u| !u.response.hits.is_empty()));
    for update in &updates {
        let texts: Vec<&str> = update.marks.iter().map(|m| m.text.as_str()).collect();
        // The forms of each word, in the order of the query; `do` is a
        // function word and none of them.
        assert_eq!(&texts[..2], ["contratos", "contrato"], "{texts:?}");
        assert_eq!(texts[2], "aluguel", "{texts:?}");
        assert!(!texts.contains(&"do"), "{texts:?}");
        // The index does not have this word, so its start was searched, also
        // after Enter.
        let unknown = update.marks.iter().find(|mark| mark.text == "garagem");
        assert!(unknown.is_some_and(|mark| mark.start), "{texts:?}");
    }

    let updates = session_updates(&engine, "??? !!!", false)?;
    assert!(!updates.is_empty());
    assert!(updates.iter().all(|update| update.marks.is_empty()));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R75, SPEC-0010-R82: the last word is the start of a word only
/// while it is typed. The results say so, and the marks of a session.
#[test]
fn typing_reaches_the_analyzer_on_every_entry_point() -> TestResult {
    let test_dir = TestDir::new("query-env-typing")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    for (name, text) in [
        ("a.txt", "Uma foto da casa."),
        ("b.txt", "As fotos ficaram na caixa."),
        ("c.txt", "Curso de fotografia para iniciantes."),
    ] {
        write(&corpus, name, text, TODAY_SECS)?;
    }
    let clock = Arc::new(FakeClock::new(NOW_MS));
    let engine = engine_at(&test_dir, &clock)?;
    engine.index_path(&corpus)?;

    let file_names = |hits: Vec<seeky_core::SearchHit>| -> Vec<String> {
        let mut names: Vec<String> = hits
            .into_iter()
            .filter_map(|hit| {
                let name = Path::new(&hit.path).file_name()?.to_string_lossy();
                Some(name.into_owned())
            })
            .collect();
        names.sort();
        names
    };
    for typing in [false, true] {
        let expected: &[&str] = if typing {
            &["a.txt", "b.txt", "c.txt"]
        } else {
            &["a.txt", "b.txt"]
        };
        let updates = session_updates(&engine, "foto", typing)?;
        assert!(!updates.is_empty());
        for update in updates {
            let marks: Vec<(&str, bool)> = update
                .marks
                .iter()
                .map(|mark| (mark.text.as_str(), mark.start))
                .collect();
            assert_eq!(marks, [("foto", typing), ("fotos", false)]);
            if update.is_final {
                assert_eq!(file_names(update.response.hits), expected, "{typing}");
            }
        }
        let request = SearchRequest {
            typing,
            ..eval_request("foto", 10)
        };
        assert_eq!(file_names(engine.search(&request)?.hits), expected);
        let ranked = engine.search_ranked(&request, &eval_options())?;
        assert_eq!(file_names(ranked.outcome.response.hits), expected);
    }
    engine.shutdown()?;
    Ok(())
}
