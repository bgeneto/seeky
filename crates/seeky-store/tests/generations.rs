//! Index-generation lifecycle tests (SPEC-0006-R31-R40): recipes and keys, the
//! background build that never disturbs the active generation, the promotion
//! rules, the space-safety checks, garbage collection, its crash resume, and
//! the disk gates.
//!
//! Every scenario is hardware-free: the corpus is synthetic, vectors are
//! fabricated, and concurrency is driven by barriers and channels, never by
//! sleeping (AGENTS.md §6 Tests).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{
    GenerationConflict, GenerationId, GenerationRecipe, IndexKind, Modality, PassageId,
    StorageEvent, StoreError, UnitRef,
};
use seeky_store::{
    AnalyzerLanguage, AnalyzerRouting, BackendDefaults, LexicalAnalyzer, ReadSnapshot, Store,
    StoreConfig, WriteCommand,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A disk probe whose free space a test can change between commands.
struct MutableDisk {
    free: AtomicU64,
}

impl seeky_store::DiskSpace for MutableDisk {
    fn free_bytes(&self) -> std::io::Result<u64> {
        Ok(self.free.load(Ordering::SeqCst))
    }
}

fn open_with_mutable(test_dir: &TestDir) -> (Store, Arc<MutableDisk>) {
    let probe = Arc::new(MutableDisk {
        free: AtomicU64::new(u64::MAX),
    });
    let store = open_with_probe(
        test_dir,
        Arc::clone(&probe) as Arc<dyn seeky_store::DiskSpace>,
    )
    .expect("store");
    (store, probe)
}

fn active_of(store: &Store, channel: &str) -> GenerationId {
    store
        .generation_status()
        .expect("status")
        .into_iter()
        .find(|status| status.channel.0 == channel)
        .and_then(|status| status.active)
        .expect("an active generation")
}

fn building_of(store: &Store, channel: &str) -> Option<GenerationId> {
    store
        .generation_status()
        .expect("status")
        .into_iter()
        .find(|status| status.channel.0 == channel)
        .and_then(|status| status.building)
}

fn begin(store: &Store, recipe: GenerationRecipe) -> GenerationId {
    let channel = recipe.channel.clone();
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(recipe))
        .expect("submit")
        .wait()
        .expect("begin");
    building_of(store, &channel.0).expect("a building generation")
}

fn promote(store: &Store, generation: GenerationId) -> Result<(), StoreError> {
    store
        .writer()
        .submit(WriteCommand::Promote(generation))?
        .wait()
        .map(|_| ())
}

fn collect(store: &Store) -> Result<(), StoreError> {
    store
        .writer()
        .submit(WriteCommand::CollectGarbage)?
        .wait()
        .map(|_| ())
}

/// `semantic_recipe` in another embedding space.
fn recipe_in_space(space_id: &str, dimension: u32) -> GenerationRecipe {
    let mut recipe = semantic_recipe(dimension);
    recipe.space.as_mut().expect("a space").space_id = space_id.to_string();
    recipe
}

/// One committed file with one passage per non-empty line, plus each passage's
/// embedding input (the text itself in these fixtures).
fn passages_of(store: &Store, root_id: &str, path: &std::path::Path) -> Vec<(PassageId, String)> {
    let snapshot = store.read().expect("snapshot");
    let file = snapshot
        .file_ids_under_path(root_id, path)
        .expect("file ids")
        .into_iter()
        .next()
        .expect("a file row");
    snapshot
        .passages_for_file(file)
        .expect("passages")
        .into_iter()
        .map(|passage| (PassageId(passage.id), passage.text))
        .collect()
}

/// A deterministic vector for one passage.
fn vector_for(unit: PassageId, dimension: usize) -> Vec<f32> {
    let mut values = vec![0.0_f32; dimension];
    values[usize::try_from(unit.0.unsigned_abs()).unwrap_or(0) % dimension] = 1.0;
    values
}

/// Commit one generation's vectors for every supplied passage.
fn embed_all(
    store: &Store,
    generation: GenerationId,
    units: &[(PassageId, String)],
    dimension: usize,
    parity_group: &str,
) -> Result<(), StoreError> {
    if units.is_empty() {
        return Ok(());
    }
    let entries = units
        .iter()
        .map(|(unit, input)| seeky_store::EmbeddedUnit {
            unit: UnitRef::Passage(*unit),
            parity_group: parity_group.to_string(),
            input: input.clone(),
            values: vector_for(*unit, dimension),
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done: Vec::new(),
        })?
        .wait()
        .map(|_| ())
}

/// One seeded corpus: the store and every file's passages.
struct Corpus {
    store: Store,
    #[allow(dead_code)]
    root: String,
    files: Vec<(PathBuf, Vec<(PassageId, String)>)>,
}

impl Corpus {
    fn units(&self) -> Vec<(PassageId, String)> {
        self.files
            .iter()
            .flat_map(|(_, units)| units.iter().cloned())
            .collect()
    }
}

fn seed(
    test_dir: &TestDir,
    files: &[(&str, &str)],
    recipe: GenerationRecipe,
) -> Result<Corpus, Box<dyn std::error::Error>> {
    let store = open(test_dir)?;
    let corpus_dir = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus_dir)?;
    let root = add_root(&store, &corpus_dir)?;
    let mut seeded = Vec::with_capacity(files.len());
    for (name, content) in files {
        let path = corpus_dir.join(name);
        write_file(&store, &root, &path, name, content)?;
        let units = passages_of(&store, &root, &path);
        seeded.push((path, units));
    }
    store.ensure_text_generation(recipe)?;
    Ok(Corpus {
        store,
        root,
        files: seeded,
    })
}

/// The component instance ids of one generation: `(kind, modality, instance)`.
fn components(test_dir: &TestDir, generation: GenerationId) -> Vec<(String, Option<String>, i64)> {
    let connection = raw(test_dir);
    let mut statement = connection
        .prepare(
            "SELECT i.kind, i.modality, i.id FROM index_instances i
             JOIN generation_components gc ON gc.instance_id = i.id
             WHERE gc.generation_id = ?1 ORDER BY i.id",
        )
        .unwrap();
    statement
        .query_map([generation.0], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn generation_state(store: &Store, test_dir: &TestDir, generation: GenerationId) -> String {
    let _ = store;
    raw(test_dir)
        .query_row(
            "SELECT state FROM generations WHERE id = ?1",
            [generation.0],
            |row| row.get(0),
        )
        .unwrap()
}

/// A `building` vector instance of one generation, made stale on purpose.
fn lag_one_building_instance(test_dir: &TestDir, generation: GenerationId) {
    let connection = raw(test_dir);
    connection
        .execute(
            "UPDATE index_instances SET applied_through = 0
             WHERE id = (
               SELECT MIN(gc.instance_id) FROM generation_components gc
               JOIN index_instances i ON i.id = gc.instance_id
               WHERE gc.generation_id = ?1 AND i.state = 'building')",
            [generation.0],
        )
        .unwrap();
}

fn catch_up(test_dir: &TestDir, generation: GenerationId) {
    let connection = raw(test_dir);
    connection
        .execute(
            "UPDATE index_instances SET applied_through =
               COALESCE((SELECT CAST(value AS INTEGER) FROM store_meta
                         WHERE key = 'commit_seq'), 0)
             WHERE id IN (
               SELECT instance_id FROM generation_components WHERE generation_id = ?1)",
            [generation.0],
        )
        .unwrap();
}

// ---------------------------------------------------------------------------
// R31: recipes, keys, and immutability
// ---------------------------------------------------------------------------

// SPEC-0006-R31
#[test]
fn recipe_change_creates_new_generation() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let first = store.ensure_text_generation(semantic_recipe(4))?;
    // The same recipe again is the same generation: no rebuild without a change.
    let again = store.ensure_text_generation(semantic_recipe(4))?;
    assert_eq!(first, again, "an unchanged recipe reuses the generation");

    let mut changed = semantic_recipe(4);
    changed.space.as_mut().expect("space").revision = "r2".into();
    let second = store.ensure_text_generation(changed)?;
    assert_ne!(second, first, "a recipe element change is a new generation");
    assert_eq!(active_of(&store, "text"), second);
    assert_eq!(generation_state(&store, &test_dir, first), "retired");

    // A lexical-only generation cannot cover the active one's vector component,
    // so it starts building and the active generation stays in place.
    let mut lexical_only = semantic_recipe(4);
    lexical_only.space = None;
    lexical_only.vectors.clear();
    let returned = store.ensure_text_generation(lexical_only)?;
    assert_eq!(returned, second, "an incomplete build never replaces it");
    let started = building_of(&store, "text").expect("a background build");
    assert_ne!(started, second);
    assert_eq!(active_of(&store, "text"), second);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R31
#[test]
fn generation_recipe_is_immutable() -> TestResult {
    let test_dir = TestDir::new()?;
    let first = {
        let store = open(&test_dir)?;
        let reference = semantic_recipe(4);
        let first = store.ensure_text_generation(reference)?;
        // Promote another generation on top and collect the first row.
        let second = store.ensure_text_generation(recipe_in_space("test/space-b", 4))?;
        assert_ne!(first, second);
        store.shutdown()?;
        first
    };
    let (recipe_before, key_before): (String, String) = {
        let connection = raw(&test_dir);
        connection
            .query_row(
                "SELECT recipe, recipe_key FROM generations WHERE id = ?1",
                [first.0],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    // Reopen (which collects the retired row's data), rebuild on top, and check
    // the recorded recipe of the live generation never changed.
    let store = open(&test_dir)?;
    store.ensure_text_generation(recipe_in_space("test/space-c", 4))?;
    collect(&store)?;
    let (recipe_after, key_after): (String, String) = {
        let connection = raw(&test_dir);
        connection
            .query_row(
                "SELECT recipe, recipe_key FROM generations WHERE id = ?1",
                [first.0],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    assert_eq!(
        recipe_before, recipe_after,
        "a recipe row is never rewritten"
    );
    assert_eq!(key_before, key_after);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R31
#[test]
fn space_key_ignores_build_only_elements() {
    // The space key is derived from the embedding-space elements only.
    let base = semantic_recipe(4);
    let space = base.space.clone().expect("a space");
    let key = seeky_store::space_key(&space).expect("space key");

    // Build-only elements: the lexical analyzer, the vector backend and its
    // quantization, and the chunking key.
    let mut analyzer = base.clone();
    analyzer.lexical = Some(seeky_core::BackendChoice {
        backend: "fts5".into(),
        backend_version: 1,
        config: LexicalAnalyzer::Fts5Porter.config_json(),
    });
    let mut backend = base.clone();
    backend.vectors[0].backend.backend = "flat-int8".into();
    backend.vectors[0].encoding = "int8".into();
    let mut chunking = base.clone();
    chunking.chunking_key = Some("chunking-v2".into());
    for recipe in [analyzer, backend, chunking] {
        assert_eq!(
            seeky_store::space_key(recipe.space.as_ref().expect("space")).expect("key"),
            key,
            "a build-only element never changes the space key"
        );
    }

    // Every space element does.
    for mutate in [
        |space: &mut seeky_core::SpaceRecipe| space.model_id = "other/model".into(),
        |space: &mut seeky_core::SpaceRecipe| space.revision = "r9".into(),
        |space: &mut seeky_core::SpaceRecipe| space.dimension = 8,
        |space: &mut seeky_core::SpaceRecipe| space.tokenizer_revision = "t9".into(),
        |space: &mut seeky_core::SpaceRecipe| space.input_recipe_version += 1,
        |space: &mut seeky_core::SpaceRecipe| space.parity_group = "pg-other".into(),
        |space: &mut seeky_core::SpaceRecipe| space.space_id = "other/space".into(),
    ] {
        let mut changed = space.clone();
        mutate(&mut changed);
        assert_ne!(
            seeky_store::space_key(&changed).expect("key"),
            key,
            "a space element is part of the space key"
        );
    }
}

// ---------------------------------------------------------------------------
// R32: space and parity safety in the writer
// ---------------------------------------------------------------------------

// SPEC-0006-R32
#[test]
fn foreign_space_vector_is_rejected() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        recipe_in_space("test/space-a", 4),
    )?;
    let generation = active_of(&corpus.store, "text");
    let units = corpus.units();
    // A producer from another parity group never writes into this space.
    let error = embed_all(&corpus.store, generation, &units, 4, "pg-foreign")
        .expect_err("a foreign parity group is refused");
    assert!(
        matches!(
            error,
            StoreError::Index(seeky_core::IndexError::SpaceMismatch)
        ),
        "unexpected {error:?}"
    );
    let connection = raw(&test_dir);
    let vectors: i64 = connection
        .query_row("SELECT COUNT(*) FROM vector_entries", [], |row| row.get(0))
        .unwrap();
    assert_eq!(vectors, 0, "the refused vector changed nothing");
    let cache: i64 = connection
        .query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))
        .unwrap();
    assert_eq!(cache, 0, "and never wrote a cache row either");
    // The recorded parity group is accepted.
    embed_all(&corpus.store, generation, &units, 4, "pg-test")?;
    assert!(corpus.store.read()?.dense_available());
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R32
#[test]
fn cache_lookup_is_scoped_by_space() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        recipe_in_space("test/space-a", 4),
    )?;
    let generation = active_of(&corpus.store, "text");
    let units = corpus.units();
    embed_all(&corpus.store, generation, &units, 4, "pg-test")?;
    let space_a = corpus
        .store
        .read()?
        .generation_space(generation)?
        .expect("live")
        .space_key
        .expect("a space");
    let mut other = semantic_recipe(4);
    other.space.as_mut().expect("space").space_id = "test/space-b".into();
    let space_b = seeky_store::space_key(other.space.as_ref().expect("space"))?;
    assert_ne!(space_a, space_b);
    let (unit, input) = units[0].clone();
    let request = [seeky_store::EmbedRequest {
        unit: UnitRef::Passage(unit),
        input: input.clone(),
    }];
    let snapshot = corpus.store.read()?;
    let hit = snapshot.lookup_embeddings(&space_a, &request)?;
    let miss = snapshot.lookup_embeddings(&space_b, &request)?;
    assert!(matches!(hit[0], seeky_store::CacheLookup::Hit(_)));
    assert!(matches!(miss[0], seeky_store::CacheLookup::Miss));
    drop(snapshot);
    corpus.store.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R33: a query in a foreign space is a typed error, never a silent skip
// ---------------------------------------------------------------------------

// SPEC-0006-R33
#[test]
fn query_in_foreign_space_is_typed_error() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let generation = active_of(&corpus.store, "text");
    embed_all(&corpus.store, generation, &corpus.units(), 4, "pg-test")?;
    let snapshot = corpus.store.read()?;
    let index = snapshot.vector(Modality::Text)?.expect("a text instance");
    let error = index
        .search(
            &seeky_core::QueryVector {
                space_key: "not-the-recorded-space",
                values: &[1.0, 0.0, 0.0, 0.0],
            },
            seeky_core::UnitFilter::All,
            10,
        )
        .expect_err("a foreign query vector is refused");
    assert!(matches!(error, seeky_core::IndexError::SpaceMismatch));
    drop(snapshot);
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R33
#[test]
fn lexical_results_survive_space_mismatch() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let generation = active_of(&corpus.store, "text");
    embed_all(&corpus.store, generation, &corpus.units(), 4, "pg-test")?;
    let snapshot = corpus.store.read()?;
    let index = snapshot.vector(Modality::Text)?.expect("a text instance");
    assert!(
        index
            .search(
                &seeky_core::QueryVector {
                    space_key: "other-space",
                    values: &[1.0, 0.0, 0.0, 0.0],
                },
                seeky_core::UnitFilter::All,
                10,
            )
            .is_err()
    );
    // The other retrievers keep serving.
    assert_eq!(lexical_ids(&snapshot, "\"alpha\"*", 10)?.len(), 1);
    assert_eq!(filename_passage_ids(&snapshot, "alpha", 10)?.len(), 1);
    drop(snapshot);
    corpus.store.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R34: the active generation keeps serving while another builds
// ---------------------------------------------------------------------------

// SPEC-0006-R34
#[test]
fn active_serves_during_build() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let active = active_of(&corpus.store, "text");
    embed_all(&corpus.store, active, &corpus.units(), 4, "pg-test")?;
    let building = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    assert_ne!(building, active);
    // The published snapshot still names the active generation, and every
    // retriever answers.
    let snapshot = corpus.store.read()?;
    assert_eq!(snapshot.text().expect("text").generation, active);
    assert_eq!(lexical_ids(&snapshot, "\"alpha\"*", 10)?.len(), 1);
    assert_eq!(filename_passage_ids(&snapshot, "alpha", 10)?.len(), 1);
    assert_eq!(vector_hits(&snapshot, &[1.0, 0.0, 0.0, 0.0], 10)?.len(), 1);
    drop(snapshot);
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R34
#[test]
fn changes_during_build_reach_both_generations() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus_dir = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus_dir)?;
    let root = add_root(&store, &corpus_dir)?;
    let before = corpus_dir.join("before.txt");
    write_file(&store, &root, &before, "before", "before passage")?;
    // Two lexical generations with different analyzers: they own different FTS
    // tables, so a change reaching both is observable.
    store.ensure_text_generation(lexical_recipe(LexicalAnalyzer::DEFAULT))?;
    let active = active_of(&store, "text");
    let building = begin(&store, lexical_recipe(LexicalAnalyzer::Fts5Porter));

    let during = corpus_dir.join("during.txt");
    write_file(&store, &root, &during, "during", "during passage")?;

    let active_lexical = components(&test_dir, active)
        .into_iter()
        .find(|(kind, _, _)| kind == "lexical")
        .expect("active lexical")
        .2;
    let building_lexical = components(&test_dir, building)
        .into_iter()
        .find(|(kind, _, _)| kind == "lexical")
        .expect("building lexical")
        .2;
    assert_ne!(
        active_lexical, building_lexical,
        "different analyzers are different components"
    );
    let connection = raw(&test_dir);
    let count = |instance: i64| -> i64 {
        connection
            .query_row(
                &format!("SELECT COUNT(*) FROM lexical_fts_{instance}"),
                [],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(count(active_lexical), 2, "the active table sees both files");
    assert_eq!(
        count(building_lexical),
        2,
        "the building table receives the change committed during its build"
    );
    // The change is really in the building table, not only counted.
    let hits = |instance: i64| -> i64 {
        connection
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM lexical_fts_{instance}
                     WHERE lexical_fts_{instance} MATCH '\"during\"*'"
                ),
                [],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(hits(building_lexical), 1);
    // Search never waits for the build.
    let snapshot = store.read()?;
    assert_eq!(snapshot.text().expect("text").generation, active);
    assert_eq!(lexical_ids(&snapshot, "\"during\"*", 10)?.len(), 1);
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R35: promotion rules and atomic publication
// ---------------------------------------------------------------------------

// SPEC-0006-R35
#[test]
fn promotion_refused_until_caught_up() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let active = active_of(&corpus.store, "text");
    embed_all(&corpus.store, active, &corpus.units(), 4, "pg-test")?;
    let building = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    embed_all(&corpus.store, building, &corpus.units(), 4, "pg-test")?;
    // A stale component (as a crash between SQLite and an external apply would
    // leave it) blocks promotion.
    lag_one_building_instance(&test_dir, building);
    let error = promote(&corpus.store, building).expect_err("not caught up");
    assert!(
        matches!(
            error,
            StoreError::GenerationConflict(GenerationConflict::NotCaughtUp(id)) if id == building
        ),
        "unexpected {error:?}"
    );
    assert_eq!(active_of(&corpus.store, "text"), active);
    catch_up(&test_dir, building);
    promote(&corpus.store, building)?;
    assert_eq!(active_of(&corpus.store, "text"), building);
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R35
#[test]
fn promotion_refused_below_active_coverage() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta"), ("beta.txt", "beta gamma")],
        semantic_recipe(4),
    )?;
    let active = active_of(&corpus.store, "text");
    let units = corpus.units();
    assert_eq!(units.len(), 2);
    embed_all(&corpus.store, active, &units, 4, "pg-test")?;

    let building = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    // Only one of two units is covered.
    embed_all(&corpus.store, building, &units[..1], 4, "pg-test")?;
    let error = promote(&corpus.store, building).expect_err("below coverage");
    assert!(
        matches!(
            error,
            StoreError::GenerationConflict(GenerationConflict::BelowCoverage(id)) if id == building
        ),
        "unexpected {error:?}"
    );
    assert_eq!(active_of(&corpus.store, "text"), active);
    // The active generation's retrievers are untouched.
    let snapshot = corpus.store.read()?;
    assert_eq!(vector_hits(&snapshot, &[1.0, 0.0, 0.0, 0.0], 10)?.len(), 2);
    drop(snapshot);

    embed_all(&corpus.store, building, &units[1..], 4, "pg-test")?;
    promote(&corpus.store, building)?;
    assert_eq!(active_of(&corpus.store, "text"), building);
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R35
#[test]
fn failed_build_leaves_active_generation_untouched() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta gamma delta epsilon")],
        semantic_recipe(4),
    )?;
    let active = active_of(&corpus.store, "text");
    let units = corpus.units();
    embed_all(&corpus.store, active, &units, 4, "pg-test")?;
    let building = begin(&corpus.store, recipe_in_space("test/space-b", 4));

    // A build that writes a bad vector fails on its own and changes nothing:
    // a wrong dimension and a foreign parity group are both typed refusals.
    let wrong_dimension = seeky_store::EmbeddedUnit {
        unit: UnitRef::Passage(units[0].0),
        parity_group: "pg-test".to_string(),
        input: units[0].1.clone(),
        values: vec![1.0, 2.0],
    };
    let dimension_error = corpus
        .store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation: building,
            entries: vec![wrong_dimension],
            jobs_done: Vec::new(),
        })?
        .wait()
        .expect_err("a wrong dimension is refused");
    assert!(
        matches!(
            dimension_error,
            StoreError::Index(seeky_core::IndexError::DimensionMismatch { .. })
        ),
        "unexpected {dimension_error:?}"
    );
    assert!(embed_all(&corpus.store, building, &units, 4, "pg-foreign").is_err());

    // The active generation is exactly as it was: still active, still complete,
    // and every retriever answers.
    assert_eq!(active_of(&corpus.store, "text"), active);
    assert_eq!(building_of(&corpus.store, "text"), Some(building));
    let snapshot = corpus.store.read()?;
    assert_eq!(snapshot.text().expect("text").generation, active);
    assert!(snapshot.dense_available());
    assert_eq!(lexical_ids(&snapshot, "\"alpha\"*", 10)?.len(), 1);
    assert_eq!(filename_passage_ids(&snapshot, "alpha", 10)?.len(), 1);
    assert_eq!(vector_hits(&snapshot, &[1.0, 0.0, 0.0, 0.0], 10)?.len(), 1);
    drop(snapshot);
    let vectors: i64 = raw(&test_dir)
        .query_row("SELECT COUNT(*) FROM vector_entries", [], |row| row.get(0))
        .unwrap();
    assert_eq!(vectors, 1, "the failed build wrote no vector");
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R35
#[test]
fn readers_never_observe_mixed_generations() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    let units = corpus.units();
    embed_all(&corpus.store, first, &units, 4, "pg-test")?;

    // The promoter records each new generation's components *before* promoting
    // it, so a reader that sees the generation published always finds the row.
    let expected: Arc<std::sync::Mutex<std::collections::HashMap<GenerationId, (i64, i64)>>> =
        Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let record = |generation: GenerationId| {
        let components = components(&test_dir, generation);
        let lexical = components
            .iter()
            .find(|(kind, _, _)| kind == "lexical")
            .expect("lexical")
            .2;
        let vector = components
            .iter()
            .find(|(kind, _, _)| kind == "vector")
            .expect("vector")
            .2;
        expected
            .lock()
            .expect("map")
            .insert(generation, (lexical, vector));
    };
    record(first);

    let threads = 4;
    let barrier = Arc::new(std::sync::Barrier::new(threads + 1));
    let observations = Arc::new(AtomicUsize::new(0));
    let store = corpus.store.clone();
    let barrier_ref = barrier.clone();
    let observations_ref = observations.clone();
    let expected_ref = expected.clone();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let store = store.clone();
            let barrier = barrier_ref.clone();
            let observations = observations_ref.clone();
            let expected = expected_ref.clone();
            scope.spawn(move || {
                barrier.wait();
                for _ in 0..400 {
                    let snapshot: ReadSnapshot = store.read().expect("snapshot");
                    let text = snapshot.text().expect("text");
                    let row = expected
                        .lock()
                        .expect("map")
                        .get(&text.generation)
                        .copied()
                        .expect("a recorded generation");
                    let lexical = text.lexical.instance().expect("ready lexical").instance_id;
                    let vector = text
                        .vector(Modality::Text)
                        .expect("vector")
                        .instance()
                        .expect("ready vector")
                        .instance_id;
                    assert_eq!(
                        (lexical, vector),
                        row,
                        "generation {} was published with other components",
                        text.generation.0
                    );
                    observations.fetch_add(1, Ordering::SeqCst);
                }
            });
        }
        barrier.wait();
        for round in 0..20 {
            // A blue/green cycle: a new generation, completed, then promoted.
            // Promotion is the only way a generation becomes active, so this is
            // the real sequence readers race against.
            let recipe = recipe_in_space(&format!("test/space-{round}"), 4);
            let next = begin(&store, recipe);
            embed_all(&store, next, &units, 4, "pg-test").expect("fill");
            record(next);
            promote(&store, next).expect("promotion");
        }
    });
    assert!(observations.load(Ordering::SeqCst) > 0);
    corpus.store.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R37: garbage collection
// ---------------------------------------------------------------------------

// SPEC-0006-R37
#[test]
fn gc_waits_for_snapshot_release() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    embed_all(&corpus.store, first, &corpus.units(), 4, "pg-test")?;
    // A search pinned on the current generation.
    let held = corpus.store.read()?;
    assert_eq!(held.text().expect("text").generation, first);

    let second = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    embed_all(&corpus.store, second, &corpus.units(), 4, "pg-test")?;
    promote(&corpus.store, second)?;
    assert_eq!(generation_state(&corpus.store, &test_dir, first), "retired");

    // The retired generation's data stays while the snapshot holds it.
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, first),
        "retired",
        "a pinned generation is not collected"
    );
    assert!(
        test_dir
            .data_dir()
            .join("index")
            .join(format!("gen-{}", first.0))
            .exists()
    );
    let first_vector = components(&test_dir, first)
        .into_iter()
        .find(|(kind, _, _)| kind == "vector")
        .expect("a vector component")
        .2;
    let instance_rows: i64 = raw(&test_dir)
        .query_row(
            "SELECT COUNT(*) FROM index_instances WHERE id = ?1",
            [first_vector],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(instance_rows, 1, "its exclusive instance survives");

    // Releasing the snapshot makes it collectible.
    drop(held);
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, first),
        "collected"
    );
    assert!(
        !test_dir
            .data_dir()
            .join("index")
            .join(format!("gen-{}", first.0))
            .exists()
    );
    let instance_rows: i64 = raw(&test_dir)
        .query_row(
            "SELECT COUNT(*) FROM index_instances WHERE id = ?1",
            [first_vector],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(instance_rows, 0, "the exclusive instance is removed");
    // Disk accounting: the storage report no longer lists that instance.
    assert!(
        !corpus
            .store
            .storage_report()?
            .index_instances
            .iter()
            .any(|entry| entry.instance_id == first_vector),
        "a collected instance leaves the storage report"
    );
    // The embedding cache of the retired space is gone; the live space stays.
    let connection = raw(&test_dir);
    let retired_space: String = connection
        .query_row(
            "SELECT space_key FROM generations WHERE id = ?1",
            [first.0],
            |row| row.get(0),
        )
        .unwrap();
    let retired_cache: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM embedding_cache WHERE space_key = ?1",
            [retired_space],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retired_cache, 0, "a collected space's cache is deleted");
    let live_cache: i64 = connection
        .query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))
        .unwrap();
    assert!(live_cache > 0, "the live generation's cache remains");
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0002-R31, SPEC-0006-R37
#[test]
fn pinned_lease_survives_a_concurrent_generation_switch() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    embed_all(&corpus.store, first, &corpus.units(), 4, "pg-test")?;

    // A lease pins the generation without opening a SQLite transaction.
    let lease = corpus.store.lease()?;
    assert_eq!(
        lease.text().expect("text").generation,
        first,
        "the lease names the generation in force when it was taken"
    );

    // A writer builds and promotes another generation while the lease lives.
    let second = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    embed_all(&corpus.store, second, &corpus.units(), 4, "pg-test")?;
    promote(&corpus.store, second)?;
    assert_eq!(
        corpus.store.read()?.text().expect("text").generation,
        second,
        "a fresh read follows the promoted generation"
    );

    // The leased reader keeps reading the generation it pinned, through a new
    // snapshot opened after the switch.
    let snapshot = corpus.store.read_leased(&lease)?;
    assert_eq!(
        snapshot.text().expect("text").generation,
        first,
        "a leased reader survives a concurrent generation switch"
    );
    assert_eq!(lexical_ids(&snapshot, "\"alpha\"*", 10)?.len(), 1);
    drop(snapshot);
    drop(lease);
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R37
#[test]
fn dropped_lease_allows_reclamation() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    embed_all(&corpus.store, first, &corpus.units(), 4, "pg-test")?;
    let first_dir = test_dir
        .data_dir()
        .join("index")
        .join(format!("gen-{}", first.0));

    // The lease alone — no open read snapshot — pins the generation.
    let lease = corpus.store.lease()?;
    assert_eq!(lease.text().expect("text").generation, first);
    let second = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    embed_all(&corpus.store, second, &corpus.units(), 4, "pg-test")?;
    promote(&corpus.store, second)?;
    assert_eq!(generation_state(&corpus.store, &test_dir, first), "retired");

    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, first),
        "retired",
        "a leased generation is not collected"
    );
    assert!(first_dir.exists(), "its directory survives");

    drop(lease);
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, first),
        "collected",
        "dropping the lease releases the generation for reclamation"
    );
    assert!(!first_dir.exists(), "its directory is removed");
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R37
#[test]
fn gc_keeps_shared_and_retained_components() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    let units = corpus.units();
    embed_all(&corpus.store, first, &units, 4, "pg-test")?;
    // The same space: every component is shared by build key.
    let shared = begin(&corpus.store, semantic_recipe(4));
    embed_all(&corpus.store, shared, &units, 4, "pg-test")?;
    promote(&corpus.store, shared)?;
    assert_eq!(generation_state(&corpus.store, &test_dir, first), "retired");
    let before = components(&test_dir, shared);
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, first),
        "collected"
    );
    assert_eq!(
        components(&test_dir, shared),
        before,
        "a shared instance is never deleted with the retired generation"
    );
    let cache: i64 = raw(&test_dir)
        .query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))
        .unwrap();
    assert!(cache > 0, "the shared space's cache stays");

    // A retained generation is never collected, even when nothing serves it.
    let retained = begin(&corpus.store, recipe_in_space("test/space-c", 4));
    embed_all(&corpus.store, retained, &units, 4, "pg-test")?;
    promote(&corpus.store, retained)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, shared),
        "retired"
    );
    raw(&test_dir)
        .execute(
            "UPDATE generations SET retained = 1 WHERE id = ?1",
            [shared.0],
        )
        .unwrap();
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, shared),
        "retired",
        "a retained generation is never collected"
    );
    assert!(
        test_dir
            .data_dir()
            .join("index")
            .join(format!("gen-{}", shared.0))
            .exists(),
        "its generation directory stays"
    );
    corpus.store.shutdown()?;
    Ok(())
}

/// The child half of `gc_resumes_after_kill`: reopen (which finishes the
/// interrupted collection) with the abort fail point armed.
fn gc_crash_child() -> ! {
    let data_dir = std::env::var("SEEKY_GC_DIR").expect("SEEKY_GC_DIR");
    let _ = Store::open(
        StoreConfig::new(&data_dir),
        Arc::new(FixedDisk { free: u64::MAX }),
    );
    std::process::exit(3)
}

// SPEC-0006-R37
#[test]
fn gc_resumes_after_kill() -> TestResult {
    if std::env::var("SEEKY_GC_DIR").is_ok() {
        gc_crash_child();
    }
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    embed_all(&corpus.store, first, &corpus.units(), 4, "pg-test")?;
    let second = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    embed_all(&corpus.store, second, &corpus.units(), 4, "pg-test")?;
    promote(&corpus.store, second)?;
    corpus.store.shutdown()?;
    // The retired generation and its directory exist; the child aborts after
    // deleting the directory and before collecting the rows.
    assert_eq!(generation_state_session(&test_dir, first), "retired");
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .arg("--exact")
        .arg("gc_resumes_after_kill")
        .arg("--nocapture")
        .env("SEEKY_GC_DIR", test_dir.data_dir())
        .env("SEEKY_STORE_FAIL_POINT", "during_gc")
        .output()
        .expect("child output");
    assert!(
        !output.status.success(),
        "the child must abort mid-collection: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !test_dir
            .data_dir()
            .join("index")
            .join(format!("gen-{}", first.0))
            .exists(),
        "the child removed the directory before dying"
    );
    // Reopening finishes the interrupted collection idempotently.
    let store = open(&test_dir)?;
    assert_eq!(generation_state(&store, &test_dir, first), "collected");
    assert!(store.read()?.text().is_some());
    collect(&store)?;
    assert_eq!(generation_state(&store, &test_dir, first), "collected");
    store.shutdown()?;
    Ok(())
}

fn generation_state_session(test_dir: &TestDir, generation: GenerationId) -> String {
    raw(test_dir)
        .query_row(
            "SELECT state FROM generations WHERE id = ?1",
            [generation.0],
            |row| row.get(0),
        )
        .unwrap()
}

// SPEC-0006-R37
#[test]
fn gc_removes_crash_leftovers_and_keeps_referenced_components() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    embed_all(&corpus.store, first, &corpus.units(), 4, "pg-test")?;
    // A referenced external component is the control: the sweep must keep it.
    let instance = install_external_vector_instance(&test_dir, &corpus.store)?;
    let location: String = raw(&test_dir)
        .query_row(
            "SELECT location FROM index_instances WHERE id = ?1",
            [instance],
            |row| row.get(0),
        )
        .unwrap();
    let index_dir = test_dir.data_dir().join("index");
    let referenced = index_dir.join(&location);
    assert!(referenced.is_dir());
    // A crash between the directory write and the row write leaves a generation
    // directory no row references; a killed instance commit can leave a
    // component directory no instance references.
    let orphan_generation = index_dir.join("gen-9999");
    std::fs::create_dir_all(&orphan_generation)?;
    std::fs::write(orphan_generation.join("GENERATION.json"), b"{}")?;
    let orphan_component = index_dir.join("components").join("b".repeat(64));
    std::fs::create_dir_all(&orphan_component)?;
    std::fs::write(orphan_component.join("data.bin"), b"orphan")?;

    collect(&corpus.store)?;
    assert!(!orphan_generation.exists(), "an orphan generation is swept");
    assert!(!orphan_component.exists(), "an orphan component is swept");
    assert!(
        referenced.is_dir(),
        "a component a live generation references is never swept"
    );
    // The report still counts that referenced component and the store is
    // consistent after the sweep.
    let report = corpus.store.storage_report()?;
    assert!(
        report
            .index_instances
            .iter()
            .any(|entry| entry.instance_id == instance && entry.external),
        "the referenced instance is still accounted"
    );
    assert_eq!(corpus.store.read()?.counts()?.documents, 1);
    corpus.store.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R38/R39/R40: build resume, disk gates, and status privacy
// ---------------------------------------------------------------------------

// SPEC-0006-R38
#[test]
fn new_request_abandons_building_generation() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let abandoned = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    let replacement = begin(&corpus.store, recipe_in_space("test/space-c", 4));
    assert_ne!(abandoned, replacement);
    assert_eq!(
        generation_state(&corpus.store, &test_dir, abandoned),
        "abandoned"
    );
    assert_eq!(building_of(&corpus.store, "text"), Some(replacement));
    // The superseded build is collectible once nothing references it.
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, abandoned),
        "collected"
    );
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R38: the recipe that is served is also another one than the recipe
// being built, so a request for it ends the build.
#[test]
fn a_request_for_the_served_recipe_abandons_the_build() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let store = &corpus.store;
    let served = active_of(store, "text");
    embed_all(store, served, &corpus.units(), 4, "pg-test")?;
    let other = recipe_in_space("test/space-b", 4);
    assert_eq!(store.ensure_text_generation(other)?, served);
    let building = building_of(store, "text").expect("a build of the other recipe");

    assert_eq!(store.ensure_text_generation(semantic_recipe(4))?, served);
    assert_eq!(building_of(store, "text"), None);
    assert_eq!(generation_state(store, &test_dir, building), "collected");
    store.clone().shutdown()?;
    Ok(())
}

// SPEC-0006-R38, SPEC-0008-R16: each start asks for the analyzer before a model
// is loaded. That changes the analyzer of what is being built; it does not give
// up the build of a new model.
#[test]
fn a_request_for_an_analyzer_keeps_the_model_of_the_build() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let store = &corpus.store;
    let served = active_of(store, "text");
    embed_all(store, served, &corpus.units(), 4, "pg-test")?;
    let begun = begin(store, recipe_in_space("test/space-b", 4));

    let neutral = AnalyzerRouting::DEFAULT;
    assert_eq!(store.ensure_text_analyzer(neutral)?, served);
    assert_eq!(building_of(store, "text"), Some(begun), "the build goes on");

    let english = AnalyzerRouting::Language(AnalyzerLanguage::En);
    assert_eq!(store.ensure_text_analyzer(english)?, served);
    let building = building_of(store, "text").expect("a build with the analyzer");
    let space = |generation| -> Result<Option<String>, StoreError> {
        let info = store.read()?.generation_space(generation)?;
        Ok(info.and_then(|info| info.space_key))
    };
    assert_eq!(space(building)?, space(begun)?, "of the same model");
    assert_ne!(space(building)?, space(served)?);
    store.clone().shutdown()?;
    Ok(())
}

/// Queue one semantic job of `generation`; its id, if there is one now.
fn semantic_job(
    corpus: &Corpus,
    rel_path: &str,
    generation: GenerationId,
) -> Result<Option<seeky_core::JobId>, StoreError> {
    let lane = seeky_core::Lane::Semantic;
    corpus
        .store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
            root_id: corpus.root.clone(),
            rel_path: seeky_core::RelPath::from(rel_path),
            lane,
            trigger: seeky_core::JobTrigger::BulkScan,
            priority: seeky_core::BAND_BULK,
            generation,
            enqueued_at_ms: 0,
        }]))?
        .wait()?;
    let snapshot = corpus.store.read()?;
    let row = snapshot.job_row(&corpus.root, rel_path, lane, generation)?;
    Ok(row.map(|row| row.id))
}

// SPEC-0007-R14, SPEC-0006 R37, R38: nobody runs the jobs of a generation that
// was given up or replaced, so they are neither waiting nor failed work, also
// when a lane held one of them or somebody queues one late.
#[test]
fn a_generation_that_is_no_longer_used_leaves_no_work() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta"), ("beta.txt", "gamma delta")],
        semantic_recipe(4),
    )?;
    let store = &corpus.store;
    let end = |id: Option<seeky_core::JobId>| -> TestResult {
        let outcome = seeky_core::JobOutcome::Failed {
            reason: seeky_core::JobErrorKind::Inference,
            attempts: 5,
        };
        let id = id.ok_or("a job row")?;
        let writer = store.writer();
        writer
            .submit(WriteCommand::FinishJob { id, outcome })?
            .wait()?;
        Ok(())
    };
    let defer = |id: Option<seeky_core::JobId>| -> TestResult {
        let retry = WriteCommand::DeferJob {
            id: id.ok_or("a job row")?,
            attempts: 1,
            not_before_ms: 0,
            reason: seeky_core::JobErrorKind::Io,
        };
        store.writer().submit(retry)?.wait()?;
        Ok(())
    };
    let semantic = || -> Result<(u64, u64), StoreError> {
        let [_, lane, _] = store.read()?.job_backlog()?;
        Ok((lane.pending, lane.failed))
    };
    let first = active_of(store, "text");
    end(semantic_job(&corpus, "alpha.txt", first)?)?;
    semantic_job(&corpus, "beta.txt", first)?;
    let second = begin(store, recipe_in_space("test/space-b", 4));
    let held = semantic_job(&corpus, "alpha.txt", second)?;
    end(semantic_job(&corpus, "beta.txt", second)?)?;
    assert_eq!(semantic()?, (2, 2));

    let third = begin(store, recipe_in_space("test/space-c", 4));
    assert_eq!(semantic()?, (1, 1), "the second build was given up");
    semantic_job(&corpus, "alpha.txt", third)?;
    promote(store, third)?;
    assert_eq!(semantic()?, (1, 0), "only the third generation has work");

    end(held)?;
    assert_eq!(semantic()?, (1, 0), "a lane held it until now");
    defer(held)?;
    assert_eq!(semantic()?, (1, 0));
    semantic_job(&corpus, "alpha.txt", first)?;
    assert_eq!(semantic()?, (1, 0), "whoever asked did not know yet");

    let fourth = begin(store, recipe_in_space("test/space-d", 4));
    semantic_job(&corpus, "beta.txt", fourth)?;
    assert_eq!(semantic()?, (2, 0));
    store
        .writer()
        .submit(WriteCommand::Abandon(fourth))?
        .wait()?;
    assert_eq!(semantic()?, (1, 0));
    store.clone().shutdown()?;
    Ok(())
}

// SPEC-0006-R39
#[test]
fn build_refused_when_disk_insufficient() -> TestResult {
    let test_dir = TestDir::new()?;
    // A store whose volume has less free space than the configured floor.
    let store = open_with_free(&test_dir, 1_000_000)?;
    let corpus_dir = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus_dir)?;
    let root = add_root(&store, &corpus_dir)?;
    let path = corpus_dir.join("alpha.txt");
    write_file(&store, &root, &path, "alpha", "alpha beta")?;
    let error = store
        .writer()
        .submit(WriteCommand::BeginGeneration(recipe_in_space(
            "test/space-b",
            4,
        )))?
        .wait()
        .expect_err("the build cannot fit");
    assert!(
        matches!(error, StoreError::InsufficientDisk { .. }),
        "unexpected {error:?}"
    );
    assert!(building_of(&store, "text").is_none(), "nothing was started");
    // The active generation still serves every query.
    assert_eq!(active_of(&store, "text"), GenerationId(1));
    let snapshot = store.read()?;
    assert_eq!(lexical_ids(&snapshot, "\"alpha\"*", 10)?.len(), 1);
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R39
#[test]
fn build_pauses_on_low_disk() -> TestResult {
    let test_dir = TestDir::new()?;
    let (store, probe) = open_with_mutable(&test_dir);
    let corpus_dir = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus_dir)?;
    let root = add_root(&store, &corpus_dir)?;
    let path = corpus_dir.join("alpha.txt");
    write_file(&store, &root, &path, "alpha", "alpha beta")?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let active = active_of(&store, "text");
    let units = passages_of(&store, &root, &path);
    let building = begin(&store, recipe_in_space("test/space-b", 4));
    let events = store.subscribe();
    // The volume drops below the floor while the build is running.
    probe.free.store(0, Ordering::SeqCst);
    let error = embed_all(&store, building, &units, 4, "pg-test")
        .expect_err("the build pauses below the floor");
    assert!(
        matches!(error, StoreError::InsufficientDisk { .. }),
        "unexpected {error:?}"
    );
    let event = events
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("a LowDisk event");
    assert!(matches!(event, StorageEvent::LowDisk { available: 0 }));
    // Search is not paused, and the build resumes once space returns.
    let snapshot = store.read()?;
    assert_eq!(snapshot.text().expect("text").generation, active);
    assert_eq!(lexical_ids(&snapshot, "\"alpha\"*", 10)?.len(), 1);
    drop(snapshot);
    probe.free.store(u64::MAX, Ordering::SeqCst);
    embed_all(&store, building, &units, 4, "pg-test")?;
    promote(&store, building)?;
    assert_eq!(active_of(&store, "text"), building);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R40
#[test]
fn generation_status_has_no_paths() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let building = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    let status = corpus.store.generation_status()?;
    let json = serde_json::to_string(&status)?;
    let data_dir = test_dir.data_dir().to_string_lossy().to_string();
    assert!(
        !json.contains(&data_dir),
        "status leaked the data dir: {json}"
    );
    assert!(!json.contains("alpha.txt"), "status leaked a file name");
    assert!(!json.contains("\\\\"), "status leaked a path separator");
    assert!(!json.contains("cache"), "status leaked a directory name");
    let text = status
        .iter()
        .find(|status| status.channel.0 == "text")
        .expect("text channel");
    assert!(text.active.is_some());
    assert_eq!(text.building, Some(building));
    assert!(
        text.active_recipe_key
            .as_deref()
            .is_some_and(|key| key.len() == 64),
        "a recipe key is a hash, not a recipe"
    );
    assert!(
        text.building_recipe_key
            .as_deref()
            .is_some_and(|key| key.len() == 64)
    );
    assert!(
        text.components
            .iter()
            .all(|component| component.build_key.len() == 64)
    );
    corpus.store.shutdown()?;
    Ok(())
}

/// The build key of the as-built defaults is what the text generation shares;
/// this keeps the helper type-checked against `BackendDefaults`.
#[test]
fn backend_defaults_match_the_helper_recipes() {
    let defaults = BackendDefaults::default();
    let recipe = lexical_recipe(LexicalAnalyzer::DEFAULT);
    assert_eq!(recipe.lexical.as_ref(), Some(&defaults.lexical));
    assert_eq!(recipe.filename.as_ref(), Some(&defaults.filename));
    assert_eq!(
        defaults.vector.backend,
        seeky_store::FLAT_INT8_MMAP,
        "the production vector backend is flat-int8-mmap"
    );
    assert_eq!(
        semantic_recipe(4).vectors[0].backend.backend,
        "exact-f32",
        "the test helper keeps the exact control"
    );
    let _ = IndexKind::Vector;
}

// SPEC-0007-R21: the scheduler's per-claim read lists exactly the building
// generations, never the active one, and is empty when nothing is building.
#[test]
fn building_generations_lists_only_the_building_generation() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let active = begin(&store, recipe_in_space("space/a", 4));
    promote(&store, active)?;
    assert!(store.read()?.building_generations()?.is_empty());
    let building = begin(&store, recipe_in_space("space/b", 4));
    let listed = store.read()?.building_generations()?;
    assert_eq!(listed, vec![building]);
    assert!(!listed.contains(&active));
    store.shutdown()?;
    Ok(())
}

fn semantic_porter_recipe(space_id: &str, dimension: u32) -> seeky_core::GenerationRecipe {
    let mut recipe = recipe_in_space(space_id, dimension);
    let analyzer = LexicalAnalyzer::Fts5Porter;
    recipe.lexical = Some(seeky_core::BackendChoice {
        backend: analyzer.backend_name().to_string(),
        backend_version: 1,
        config: analyzer.config_json(),
    });
    recipe
}

// SPEC-0006-R37: collecting a retired generation whose lexical instance was
// shared with the active generation must remove its generation_components link,
// so a later generation that switches analyzers can collect that lexical
// instance without failing with a foreign key constraint error.
#[test]
fn gc_releases_shared_component_links_for_later_collection() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    embed_all(&corpus.store, first, &corpus.units(), 4, "pg-test")?;

    // Generation 2 changes embedding space while sharing the lexical FTS instance.
    let second = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    embed_all(&corpus.store, second, &corpus.units(), 4, "pg-test")?;
    promote(&corpus.store, second)?;
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, first),
        "collected"
    );

    // Generation 3 switches to a different lexical analyzer so the old shared
    // lexical instance is now unreferenced and must be collected cleanly.
    let third = begin(&corpus.store, semantic_porter_recipe("test/space-c", 4));
    embed_all(&corpus.store, third, &corpus.units(), 4, "pg-test")?;
    promote(&corpus.store, third)?;
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, second),
        "collected"
    );
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R37: collecting a retired generation with a non-shared instance
// must not delete an external component directory shared with the active
// generation.
#[test]
fn gc_keeps_shared_external_component_when_other_instance_is_collected() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    embed_all(&corpus.store, first, &corpus.units(), 4, "pg-test")?;
    let ext_instance = install_external_vector_instance(&test_dir, &corpus.store)?;
    let location: String = raw(&test_dir).query_row(
        "SELECT location FROM index_instances WHERE id = ?1",
        [ext_instance],
        |row| row.get(0),
    )?;
    let shared_dir = test_dir.data_dir().join("index").join(&location);
    assert!(shared_dir.is_dir());

    // Build generation 2 with a different vector space (so first's SQLite vector
    // instance is unshared) and share the external component across both
    // generations (as when two generations share an external lexical/filename
    // component while changing embedding space).
    let second = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    embed_all(&corpus.store, second, &corpus.units(), 4, "pg-test")?;
    {
        let conn = raw(&test_dir);
        let commit_seq: i64 = conn.query_row(
            "SELECT CAST(value AS INTEGER) FROM store_meta WHERE key = 'commit_seq'",
            [],
            |row| row.get(0),
        )?;
        // Mark the shared external instance as a filename component so coverage
        // counts stay tied to each generation's own text vector instance.
        conn.execute(
            "UPDATE index_instances SET kind = 'filename', modality = NULL, applied_through = ?1 WHERE id = ?2",
            rusqlite::params![commit_seq, ext_instance],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO generation_components(generation_id, instance_id) VALUES (?1, ?2)",
            rusqlite::params![second.0, ext_instance],
        )?;
    }
    corpus.store.refresh_manifests()?;
    promote(&corpus.store, second)?;

    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, first),
        "collected"
    );
    assert!(
        shared_dir.is_dir(),
        "external component shared with active generation must not be deleted"
    );
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R37: a retired generation pinned by a live reader lease must keep
// its shared components alive even while another unblocked retired generation
// sharing those components is collected.
#[test]
fn gc_protects_instances_shared_with_pinned_retired_generation() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = seed(
        &test_dir,
        &[("alpha.txt", "alpha beta")],
        semantic_recipe(4),
    )?;
    let first = active_of(&corpus.store, "text");
    embed_all(&corpus.store, first, &corpus.units(), 4, "pg-test")?;

    // Generation 2 shares the default lexical instance with generation 1.
    let second = begin(&corpus.store, recipe_in_space("test/space-b", 4));
    embed_all(&corpus.store, second, &corpus.units(), 4, "pg-test")?;
    promote(&corpus.store, second)?;
    // Pin a reader on generation 2 BEFORE promoting generation 3.
    let pinned_snapshot = corpus.store.read()?;

    // Generation 3 switches lexical analyzer, retiring generation 2 (still pinned).
    let third = begin(&corpus.store, semantic_porter_recipe("test/space-c", 4));
    embed_all(&corpus.store, third, &corpus.units(), 4, "pg-test")?;
    promote(&corpus.store, third)?;

    // Collecting now collects generation 1 (unblocked) while generation 2 stays
    // pinned; generation 2's shared lexical FTS table must remain readable!
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, first),
        "collected"
    );
    assert_eq!(
        generation_state(&corpus.store, &test_dir, second),
        "retired"
    );
    assert!(
        !lexical_ids(&pinned_snapshot, "alpha", 10)?.is_empty(),
        "pinned retired generation's lexical table must remain intact"
    );
    drop(pinned_snapshot);
    collect(&corpus.store)?;
    assert_eq!(
        generation_state(&corpus.store, &test_dir, second),
        "collected"
    );
    corpus.store.shutdown()?;
    Ok(())
}

// SPEC-0006-R37: orphan crash directories are swept even when no retired
// generation is pending collection.
#[test]
fn gc_sweeps_orphans_even_without_collectible_generations() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let index_dir = test_dir.data_dir().join("index");
    let orphan_gen = index_dir.join("gen-9999");
    std::fs::create_dir_all(&orphan_gen)?;
    std::fs::write(orphan_gen.join("GENERATION.json"), b"{}")?;
    let orphan_comp = index_dir.join("components").join("c".repeat(64));
    std::fs::create_dir_all(&orphan_comp)?;
    std::fs::write(orphan_comp.join("data.bin"), b"orphan")?;

    collect(&store)?;
    assert!(
        !orphan_gen.exists(),
        "orphan gen dir swept with 0 retired gens"
    );
    assert!(
        !orphan_comp.exists(),
        "orphan component dir swept with 0 retired gens"
    );
    store.shutdown()?;
    Ok(())
}
