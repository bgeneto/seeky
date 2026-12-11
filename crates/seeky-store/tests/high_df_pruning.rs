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

    let pruned = common::lexical_ids(&store.read()?, "\"de\"* OR \"garantia\"*", 50)?;
    assert_eq!(
        pruned.len(),
        2,
        "a 100%-DF term is pruned while the content term keeps its two hits"
    );
    // The same rule applies to an explicit k1/b pair (SPEC-0010-R34/R63).
    let snapshot = store.read()?;
    let index = snapshot.lexical()?.expect("lexical index");
    let tuned = index
        .search_with_bm25(
            &seeky_core::LexicalQuery {
                text: "\"de\"* OR \"garantia\"*".to_string(),
            },
            Some(seeky_core::Bm25Parameters { k1: 1.0, b: 0.6 }),
            seeky_core::UnitFilter::All,
            50,
        )
        .map_err(seeky_store::StoreError::Index)?;
    assert_eq!(
        tuned.len(),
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
    let grown = common::lexical_ids(&store.read()?, "\"alpha\"* OR \"raridade\"*", 50)?;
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
    let after_switch = common::lexical_ids(&snapshot, "\"de\"* OR \"garantia\"*", 50)?;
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
        [format!("high_df_v1:{old}")],
        |row| row.get(0),
    )?;
    assert_eq!(old_rows, 0, "the retired instance's memo is deleted");
    let promoted_rows: i64 = connection.query_row(
        "SELECT count(*) FROM store_meta WHERE key = ?1",
        [format!("high_df_v1:{promoted}")],
        |row| row.get(0),
    )?;
    assert_eq!(promoted_rows, 1, "the served instance keeps its memo");
    Ok(())
}
