//! Query-time high-DF pruning at the store boundary (ADR-0070,
//! SPEC-0006-R44, SPEC-0010-R63).

mod common;

use common::{TestDir, TestResult};
use seeky_store::{TestHooks, WriteCommand};

fn lexical_instance(snapshot: &seeky_store::ReadSnapshot) -> i64 {
    snapshot
        .text()
        .and_then(|generation| generation.lexical.instance())
        .map(|instance| instance.instance_id)
        .expect("a ready lexical instance")
}

fn open(dir: &TestDir) -> seeky_store::Store {
    let hooks = TestHooks {
        high_df_ratio: Some(0.50),
        high_df_min_passages: Some(5),
        ..TestHooks::default()
    };
    common::open_with(dir, hooks).expect("store")
}

#[test]
fn high_df_cache_refreshes_on_corpus_growth_and_generation_switch() -> TestResult {
    let dir = TestDir::new()?;
    let store = open(&dir);
    let root_path = dir.join("corpus");
    std::fs::create_dir_all(&root_path)?;
    let root = common::add_root(&store, &root_path)?;
    let instance = lexical_instance(&store.read()?);

    // Ten one-passage files: "de" in every one, "alpha" in six, "garantia" in
    // two. At ten units the 50% threshold is five.
    for index in 0..10 {
        let content = if index < 6 {
            if index < 2 {
                format!("documento {index} de alpha garantia")
            } else {
                format!("documento {index} de alpha comum")
            }
        } else {
            format!("documento {index} de raro comum")
        };
        common::write_file(
            &store,
            &root,
            &root_path.join(format!("doc-{index}.txt")),
            &format!("doc-{index}"),
            &content,
        )?;
    }
    assert_eq!(
        store.high_df_cached_units(instance),
        Some(10),
        "the writer refreshes the high-DF set as the corpus crosses the minimum"
    );

    let pruned = common::lexical_ids(&store.read()?, "de garantia", 50)?;
    assert_eq!(
        pruned.len(),
        2,
        "a 100%-DF term is pruned while the content term keeps its two hits"
    );
    // The same rule applies to an explicit k1/b pair (SPEC-0010-R34/R63).
    let snapshot = store.read()?;
    let index = snapshot.lexical()?.expect("lexical index");
    let mut query =
        seeky_core::LexicalQuery::of_words("de garantia", seeky_core::WordStart::Typing);
    query.bm25 = seeky_core::Bm25Parameters { k1: 1.0, b: 0.6 };
    let tuned = index
        .search(&query, seeky_core::UnitFilter::All, 50)
        .map_err(seeky_store::StoreError::Index)?;
    assert_eq!(
        tuned.passages.len(),
        2,
        "custom BM25 uses the same pruned expression"
    );

    // Grow to twenty units without "alpha": at the new 50% threshold (ten),
    // "alpha" is no longer high-DF. A stale cache built at ten units would
    // still prune it and return zero.
    for index in 10..20 {
        common::write_file(
            &store,
            &root,
            &root_path.join(format!("doc-{index}.txt")),
            &format!("doc-{index}"),
            &format!("documento {index} de beta"),
        )?;
    }
    assert!(
        store
            .high_df_cached_units(instance)
            .is_some_and(|units| (18..=20).contains(&units)),
        "the writer refreshed within the 20% band as the corpus grew"
    );
    let grown = common::lexical_ids(&store.read()?, "alpha raridade", 50)?;
    assert_eq!(
        grown.len(),
        6,
        "after the 20% refresh, alpha is no longer a high-DF term"
    );

    // Switch the active generation to a second lexical instance. Files written
    // while it is building reach it, and promotion refreshes its set.
    let recipe = common::lexical_recipe(seeky_store::LexicalAnalyzer::Fts5Porter);
    store.ensure_text_generation(recipe.clone())?;
    for index in 20..22 {
        common::write_file(
            &store,
            &root,
            &root_path.join(format!("doc-{index}.txt")),
            &format!("doc-{index}"),
            &format!("documento {index} de gamma"),
        )?;
    }
    let promoted = store.ensure_text_generation(recipe)?;
    let snapshot = store.read()?;
    assert_eq!(
        snapshot.text().map(|generation| generation.generation),
        Some(promoted)
    );
    let switched = lexical_instance(&snapshot);
    assert_ne!(
        switched, instance,
        "the promoted generation owns a new FTS table"
    );
    assert!(
        store
            .high_df_cached_units(switched)
            .is_some_and(|units| (21..=22).contains(&units)),
        "the promoted lexical instance has its own refreshed set"
    );
    let after_switch = common::lexical_ids(&snapshot, "de garantia", 50)?;
    assert_eq!(
        after_switch.len(),
        2,
        "pruning follows the instance that now serves text"
    );

    store.shutdown()?;
    Ok(())
}

/// ADR-0095: collecting a retired generation removes its high-DF memo, while
/// the promoted instance keeps its own row.
#[test]
fn high_df_memo_of_a_retired_instance_is_deleted() -> TestResult {
    let dir = TestDir::new()?;
    let store = open(&dir);
    let root_path = dir.join("corpus");
    std::fs::create_dir_all(&root_path)?;
    let root = common::add_root(&store, &root_path)?;
    for index in 0..10 {
        common::write_file(
            &store,
            &root,
            &root_path.join(format!("doc-{index}.txt")),
            &format!("doc-{index}"),
            &format!("documento {index} de alpha"),
        )?;
    }
    let old = lexical_instance(&store.read()?);

    let recipe = common::lexical_recipe(seeky_store::LexicalAnalyzer::Fts5Porter);
    store.ensure_text_generation(recipe.clone())?;
    for index in 10..12 {
        common::write_file(
            &store,
            &root,
            &root_path.join(format!("doc-{index}.txt")),
            &format!("doc-{index}"),
            &format!("documento {index} de beta"),
        )?;
    }
    store.ensure_text_generation(recipe)?;
    let promoted = lexical_instance(&store.read()?);
    assert_ne!(promoted, old, "promotion creates a new lexical instance");

    store
        .writer()
        .submit(WriteCommand::CollectGarbage)?
        .wait()?;
    store.shutdown()?;

    let connection = rusqlite::Connection::open(dir.data_dir().join("seeky.db"))?;
    let old_rows: i64 = connection.query_row(
        "SELECT count(*) FROM store_meta WHERE key = ?1",
        [format!("high_df_v2:{old}")],
        |row| row.get(0),
    )?;
    assert_eq!(old_rows, 0, "the retired instance's memo is deleted");
    let promoted_rows: i64 = connection.query_row(
        "SELECT count(*) FROM store_meta WHERE key = ?1",
        [format!("high_df_v2:{promoted}")],
        |row| row.get(0),
    )?;
    assert_eq!(promoted_rows, 1, "the served instance keeps its memo");
    Ok(())
}

/// Ten one-passage files, stored in order: each has "de" and "que" and the
/// content word "comum"; the first three have "raro". A search for common
/// words only may read three passages.
struct Newest {
    store: seeky_store::Store,
    /// The file and the passage of each, in the order in which they were
    /// stored.
    stored: Vec<(seeky_core::FileId, i64)>,
    _dir: TestDir,
}

impl Newest {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let dir = TestDir::new()?;
        let store = common::open_with(
            &dir,
            TestHooks {
                high_df_ratio: Some(0.50),
                high_df_min_passages: Some(5),
                common_words_passages: Some(3),
                ..TestHooks::default()
            },
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path)?;
        let root = common::add_root(&store, &root_path)?;
        let mut stored = Vec::new();
        for index in 0..10 {
            let path = root_path.join(format!("doc-{index}.txt"));
            let rare = if index < 3 { " raro" } else { "" };
            let content = format!("de que comum{rare} numero{index}");
            common::write_file(&store, &root, &path, &format!("doc-{index}"), &content)?;
            let snapshot = store.read()?;
            let file = snapshot.file_ids_under_path(&root, &path)?[0];
            let passage = common::first_passage(&snapshot, file)?.expect("a passage");
            stored.push((file, passage.0));
        }
        Ok(Self {
            store,
            stored,
            _dir: dir,
        })
    }

    /// The query of these words, each a function word when the analyzer says
    /// so: a query of function words only has them as concepts.
    fn search(
        &self,
        query: &seeky_core::LexicalQuery,
        files: Option<&[usize]>,
    ) -> Result<seeky_core::LexicalAnswer, Box<dyn std::error::Error>> {
        let set = files.map(|files| {
            seeky_core::FileSet::new(files.iter().map(|&at| self.stored[at].0).collect())
        });
        let filter = set
            .as_ref()
            .map_or(seeky_core::UnitFilter::All, seeky_core::UnitFilter::Files);
        let snapshot = self.store.read()?;
        let index = snapshot.lexical()?.expect("lexical index");
        Ok(index
            .search(query, filter, 50)
            .map_err(seeky_store::StoreError::Index)?)
    }

    /// The files of the answer, by the order in which they were stored.
    fn found(&self, answer: &seeky_core::LexicalAnswer) -> Vec<usize> {
        let mut found: Vec<usize> = answer
            .passages
            .iter()
            .map(|hit| {
                self.stored
                    .iter()
                    .position(|&(_, passage)| passage == hit.unit.0)
                    .expect("a stored passage")
            })
            .collect();
        found.sort_unstable();
        found
    }
}

fn words(words: &str) -> seeky_core::LexicalQuery {
    seeky_core::LexicalQuery::of_words(words, seeky_core::WordStart::Never)
}

fn left_unread(answer: &seeky_core::LexicalAnswer) -> bool {
    answer.evidence.as_ref().expect("evidence").left_unread()
}

// SPEC-0010-R95.
#[test]
fn a_search_for_common_words_only_reads_the_newest_passages() -> TestResult {
    let corpus = Newest::new()?;
    let all: Vec<usize> = (0..10).collect();

    // One function word, two of them, and another word above the limit.
    for query in ["de", "de que", "comum", "de comum"] {
        let answer = corpus.search(&words(query), None)?;
        assert_eq!(corpus.found(&answer), [7, 8, 9], "{query}");
        assert!(left_unread(&answer), "{query}");
    }
    // A function word beside them, not only as a concept.
    let mut beside = words("comum");
    beside.function_words = vec!["de".to_string()];
    assert_eq!(corpus.found(&corpus.search(&beside, None)?), [7, 8, 9]);
    // One that the longer query would keep: the search reads all.
    beside.function_words = vec!["os".to_string()];
    assert_eq!(corpus.found(&corpus.search(&beside, None)?), all);

    // The newest of those that pass the filter; more of them have the word.
    let answer = corpus.search(&words("de"), Some(&[0, 1, 2, 3, 4]))?;
    assert_eq!(corpus.found(&answer), [2, 3, 4]);
    assert!(left_unread(&answer));
    // As many as may be read: none is left.
    for files in [&[0, 1, 2][..], &[1]] {
        let answer = corpus.search(&words("de"), Some(files))?;
        assert_eq!(corpus.found(&answer), files, "{files:?}");
        assert!(!left_unread(&answer), "{files:?}");
    }

    // A word that stays in the search reads all of its passages.
    let answer = corpus.search(&words("de raro"), None)?;
    assert_eq!(corpus.found(&answer), [0, 1, 2]);
    assert!(!left_unread(&answer));
    // So does a search with a quoted phrase or a strict operator.
    let mut exact = words("de que");
    exact.exact = true;
    let answer = corpus.search(&exact, None)?;
    assert_eq!(corpus.found(&answer), all);
    assert!(!left_unread(&answer));
    Ok(())
}

// SPEC-0010-R95: the counts are those of the passages that were read.
#[test]
fn a_search_for_common_words_only_counts_what_it_read() -> TestResult {
    let corpus = Newest::new()?;
    let answer = corpus.search(&words("comum"), None)?;
    let (oldest, newest) = (corpus.stored[0], corpus.stored[9]);
    let counts = answer
        .evidence
        .as_ref()
        .expect("evidence")
        .counts(
            &[
                seeky_core::PassageId(oldest.1),
                seeky_core::PassageId(newest.1),
            ],
            &[oldest.0, newest.0],
            &corpus.store.read()?,
        )
        .map_err(seeky_store::StoreError::Index)?;
    // All passages of the index, and those that were read that have the word.
    assert_eq!(counts.passages, 10);
    assert_eq!(counts.with, [Some(3)]);
    assert_eq!(counts.in_passages, [0, 1]);
    assert_eq!(counts.tokens[0], None);
    assert_eq!(counts.file_passages, [1, 1]);
    assert_eq!(counts.in_files, [0, 1]);
    Ok(())
}

/// Time of a search for one common word over 100,000 passages, with all of
/// them read and with the newest 20,000, and of the statement that the cut of
/// a list asks (SPEC-0010-R94, R95).
///
/// Run with:
/// `cargo test --release -p seeky-store --test high_df_pruning common_words_microbenchmark -- --ignored --nocapture`
#[test]
#[ignore = "release microbenchmark; run explicitly with --release --ignored"]
#[allow(clippy::print_stdout)]
fn common_words_microbenchmark() -> TestResult {
    use seeky_core::{Hydration, PassageId, UnitFilter, UnitRef};

    const FILES: usize = 2_000;
    const PASSAGES_PER_FILE: usize = 50;
    let dir = TestDir::new()?;
    let store = common::open_with(&dir, TestHooks::default())?;
    let root_path = dir.join("corpus");
    std::fs::create_dir_all(&root_path)?;
    let root = common::add_root(&store, &root_path)?;
    let mut files = Vec::with_capacity(FILES);
    for file in 0..FILES {
        let mut content = String::new();
        for passage in 0..PASSAGES_PER_FILE {
            let number = file * PASSAGES_PER_FILE + passage;
            content.push_str("de");
            for word in 0..60 {
                content.push_str(&format!(" w{}", (number * 31 + word * 17) % 5_000));
            }
            content.push('\n');
        }
        let path = root_path.join(format!("doc-{file}.txt"));
        common::write_file(&store, &root, &path, &format!("doc-{file}"), &content)?;
        files.push(store.read()?.file_ids_under_path(&root, &path)?[0]);
    }

    let half = seeky_core::FileSet::new(files.iter().copied().step_by(2).collect());
    let snapshot = store.read()?;
    let index = snapshot.lexical()?.expect("lexical index");
    let p50 = |run: &mut dyn FnMut() -> usize| {
        // The first run warms the page cache.
        let found = run();
        let mut samples: Vec<f64> = (0..21)
            .map(|_| {
                let started = std::time::Instant::now();
                std::hint::black_box(run());
                started.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        samples.sort_unstable_by(f64::total_cmp);
        (samples[samples.len() / 2], found)
    };
    for (filter_name, filter) in [
        ("no filter", UnitFilter::All),
        ("half of the files", UnitFilter::Files(&half)),
    ] {
        for (name, exact) in [("all read", true), ("newest 20,000", false)] {
            let mut query = words("de");
            query.exact = exact;
            let (ms, found) = p50(&mut || {
                index
                    .search(&query, filter, 400)
                    .expect("search")
                    .passages
                    .len()
            });
            println!(
                "common_words_microbenchmark: {filter_name}, {name}: p50 {ms:.2} ms, {found} passages"
            );
        }
    }
    let units: Vec<UnitRef> = (0..400)
        .map(|at| UnitRef::Passage(PassageId(1 + at * 241)))
        .collect();
    let (ms, found) = p50(&mut || snapshot.places(&units).expect("places").len());
    println!("common_words_microbenchmark: places of {found} passages: p50 {ms:.3} ms");
    Ok(())
}
