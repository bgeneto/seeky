//! The content-addressed embedding cache at the store seam (SPEC-0007 R22-R26,
//! §5.5).
//!
//! These tests drive the two properties the engine relies on: a cache key is
//! scoped by the generation's embedding space (so a recipe, version, or model
//! change is a miss rather than a wrong vector), and an identical preimage
//! shares one cache entry across files. The corrupt-row case proves a damaged
//! row is a miss, never a hit that would poison the index.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{PassageId, UnitRef};
use seeky_store::{CacheLookup, EmbedRequest, GenerationRecipe, Store, WriteCommand};

/// Begin and promote a text generation, returning it.
///
/// Promotion passes only because the new generation shares the active
/// generation's lexical and filename instances and has no vector units to
/// cover yet (the lexical-only start of SPEC-0006 §5.3).
fn begin_and_promote(store: &Store, recipe: GenerationRecipe) -> seeky_core::GenerationId {
    let building = begin(store, recipe);
    promote(store, building);
    building
}

/// Begin a text generation without promoting it (a background build).
fn begin(store: &Store, recipe: GenerationRecipe) -> seeky_core::GenerationId {
    let channel = recipe.channel.clone();
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(recipe))
        .unwrap()
        .wait()
        .unwrap();
    store
        .generation_status()
        .unwrap()
        .into_iter()
        .find(|status| status.channel == channel)
        .and_then(|status| status.building)
        .expect("a building generation")
}

fn promote(store: &Store, generation: seeky_core::GenerationId) {
    store
        .writer()
        .submit(WriteCommand::Promote(generation))
        .unwrap()
        .wait()
        .unwrap();
}

fn space_of(store: &Store, generation: seeky_core::GenerationId) -> String {
    store
        .read()
        .unwrap()
        .generation_space(generation)
        .unwrap()
        .expect("a live generation")
        .space_key
        .expect("a generation with an embedding space")
}

/// The first passage id of `path`.
fn first_passage(store: &Store, root_id: &str, path: &std::path::Path) -> PassageId {
    let snapshot = store.read().unwrap();
    let file = snapshot
        .file_ids_under_path(root_id, path)
        .unwrap()
        .into_iter()
        .next()
        .expect("a file row");
    let passage = snapshot.passages_for_file(file).unwrap()[0].id;
    PassageId(passage)
}

/// `semantic_recipe` with a different embedding space identity.
fn recipe_in_space(dimension: u32, space_id: &str) -> GenerationRecipe {
    let mut recipe = semantic_recipe(dimension);
    recipe.space.as_mut().expect("a space").space_id = space_id.to_string();
    recipe
}

/// `semantic_recipe` with a different input-recipe version.
fn recipe_with_input_version(dimension: u32, version: u32) -> GenerationRecipe {
    let mut recipe = semantic_recipe(dimension);
    recipe.space.as_mut().expect("a space").input_recipe_version = version;
    recipe
}

fn commit_one(store: &Store, generation: seeky_core::GenerationId, unit: PassageId, input: &str) {
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries: vec![embedded(UnitRef::Passage(unit), input, vec![0.5; 4])],
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
}

fn lookup(store: &Store, space_key: &str, unit: PassageId, input: &str) -> CacheLookup {
    let requests = [EmbedRequest {
        unit: UnitRef::Passage(unit),
        input: input.to_string(),
    }];
    store
        .read()
        .unwrap()
        .lookup_embeddings(space_key, &requests)
        .unwrap()
        .into_iter()
        .next()
        .expect("one lookup")
}

// SPEC-0007-R25: a new generation of a different embedding space never reuses a
// vector cached under the previous space.
#[test]
fn generation_change_misses() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    let path = test_dir.join("corpus/renewal.txt");
    write_file(
        &store,
        &root,
        &path,
        "renewal",
        "The renewal of the annual contract.\n",
    )?;
    let passage = first_passage(&store, &root, &path);
    let input = "The renewal of the annual contract.";

    let first = begin_and_promote(&store, recipe_in_space(4, "test/space-a"));
    let first_space = space_of(&store, first);
    commit_one(&store, first, passage, input);
    assert!(matches!(
        lookup(&store, &first_space, passage, input),
        CacheLookup::Hit(_)
    ));

    let second = begin(&store, recipe_in_space(4, "test/space-b"));
    let second_space = space_of(&store, second);
    assert_ne!(
        first_space, second_space,
        "a different space has a different cache key"
    );
    assert!(
        matches!(
            lookup(&store, &second_space, passage, input),
            CacheLookup::Miss
        ),
        "the cached vector is unreachable from the new generation's space"
    );
    // The old generation's row is untouched: the cache is additive, not edited.
    assert!(matches!(
        lookup(&store, &first_space, passage, input),
        CacheLookup::Hit(_)
    ));
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R25: changing the input-recipe version is a new cache key even
// though the passage text and the model are unchanged.
#[test]
fn input_recipe_version_change_changes_the_embed_key() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    let path = test_dir.join("corpus/renewal.txt");
    write_file(
        &store,
        &root,
        &path,
        "renewal",
        "The renewal of the annual contract.\n",
    )?;
    let passage = first_passage(&store, &root, &path);
    let input = "The renewal of the annual contract.";

    let version = seeky_store::TEXT_INPUT_RECIPE_VERSION;
    let current = begin_and_promote(&store, recipe_with_input_version(4, version));
    commit_one(&store, current, passage, input);
    let current_space = space_of(&store, current);
    assert!(matches!(
        lookup(&store, &current_space, passage, input),
        CacheLookup::Hit(_)
    ));

    let next = begin(&store, recipe_with_input_version(4, version + 1));
    let next_space = space_of(&store, next);
    assert_ne!(
        current_space, next_space,
        "the recipe version is part of the cache key"
    );
    assert!(
        matches!(
            lookup(&store, &next_space, passage, input),
            CacheLookup::Miss
        ),
        "a vector produced under the previous recipe is never reused"
    );
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R24: one preimage in two files is one cache entry, shared by both.
#[test]
fn identical_passage_in_two_files_shares_one_cache_entry() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    let first_path = test_dir.join("corpus/alpha.txt");
    let second_path = test_dir.join("corpus/beta.txt");
    let shared = "The annual budget covers local search.";
    write_file(&store, &root, &first_path, "alpha", shared)?;
    write_file(&store, &root, &second_path, "beta", shared)?;
    let generation = begin_and_promote(&store, semantic_recipe(4));
    let space = space_of(&store, generation);
    let first = first_passage(&store, &root, &first_path);
    let second = first_passage(&store, &root, &second_path);
    assert_ne!(first, second, "the two files hold distinct passage ids");

    commit_one(&store, generation, first, shared);
    commit_one(&store, generation, second, shared);

    let rows: i64 =
        raw(&test_dir).query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))?;
    assert_eq!(rows, 1, "identical preimages share one cache row");
    assert!(matches!(
        lookup(&store, &space, first, shared),
        CacheLookup::Hit(_)
    ));
    assert!(matches!(
        lookup(&store, &space, second, shared),
        CacheLookup::Hit(_)
    ));
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R22: one miss writes the cache row and the vector entry together,
// and a repeated commit is an idempotent upsert, never a second entry.
#[test]
fn cache_miss_embeds_once_and_writes_cache_atomically() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    let path = test_dir.join("corpus/renewal.txt");
    write_file(
        &store,
        &root,
        &path,
        "renewal",
        "The renewal of the annual contract.\n",
    )?;
    let generation = begin_and_promote(&store, semantic_recipe(4));
    let space = space_of(&store, generation);
    let passage = first_passage(&store, &root, &path);
    let input = "The renewal of the annual contract.";

    for _ in 0..2 {
        commit_one(&store, generation, passage, input);
    }
    let connection = raw(&test_dir);
    let cache_rows: i64 =
        connection.query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))?;
    assert_eq!(cache_rows, 1, "one cache row for one preimage");
    let vectors: i64 = connection.query_row(
        "SELECT COUNT(*) FROM vector_entries WHERE unit_id = ?1",
        [passage.0],
        |row| row.get(0),
    )?;
    assert_eq!(vectors, 1, "one vector entry for the passage");
    assert!(matches!(
        lookup(&store, &space, passage, input),
        CacheLookup::Hit(_)
    ));
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R25: no lookup ever returns a vector committed under another
// recipe version, for any of a set of preimages (property over a small domain).
#[test]
fn cache_never_returns_a_vector_from_another_recipe() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    let path = test_dir.join("corpus/renewal.txt");
    write_file(
        &store,
        &root,
        &path,
        "renewal",
        "The renewal of the annual contract.\n",
    )?;
    let passage = first_passage(&store, &root, &path);
    let version = seeky_store::TEXT_INPUT_RECIPE_VERSION;
    let current = begin_and_promote(&store, recipe_with_input_version(4, version));
    let mut inputs = Vec::new();
    for index in 0..8 {
        let input = format!("preimage {index} of the annual contract renewal");
        commit_one(&store, current, passage, &input);
        inputs.push(input);
    }
    let next = begin(&store, recipe_with_input_version(4, version + 1));
    let next_space = space_of(&store, next);
    for input in &inputs {
        assert!(
            matches!(
                lookup(&store, &next_space, passage, input),
                CacheLookup::Miss
            ),
            "recipe version {} must not reach a version {} vector",
            version + 1,
            version
        );
    }
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R22/R36: a corrupt cache row is a miss, so the passage is
// re-embedded instead of writing garbage or failing the job.
#[test]
fn corrupt_cache_row_is_a_miss_not_a_hit() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    let path = test_dir.join("corpus/renewal.txt");
    write_file(
        &store,
        &root,
        &path,
        "renewal",
        "The renewal of the annual contract.\n",
    )?;
    let generation = begin_and_promote(&store, semantic_recipe(4));
    let space = space_of(&store, generation);
    let passage = first_passage(&store, &root, &path);
    let input = "The renewal of the annual contract.";
    commit_one(&store, generation, passage, input);
    assert!(matches!(
        lookup(&store, &space, passage, input),
        CacheLookup::Hit(_)
    ));

    // Three shapes of damage: an odd byte length, a NaN component, and an empty
    // vector. None may be served as a hit (SPEC-0007-R36: no panic).
    for damage in ["x'0000'", "x'0000C07F000000000000000000000000'", "x''"] {
        raw(&test_dir).execute(&format!("UPDATE embedding_cache SET vector = {damage}"), [])?;
        assert!(
            matches!(lookup(&store, &space, passage, input), CacheLookup::Miss),
            "corrupt row must be a miss: {damage}"
        );
    }
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R19 (v0.6): a companion's vectors fill the cache only. The next
// lookup of the same input is a hit, and no vector entry or job completion is
// written, so the companion's own job still commits its file (R17, R22).
#[test]
fn cache_embeddings_fills_the_cache_without_vector_entries() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    let path = test_dir.join("corpus/companion.txt");
    write_file(
        &store,
        &root,
        &path,
        "companion",
        "A companion passage embedded in another file's window.\n",
    )?;
    let generation = begin_and_promote(&store, semantic_recipe(4));
    let space = space_of(&store, generation);
    let passage = first_passage(&store, &root, &path);
    let input = "A companion passage embedded in another file's window.";
    assert!(matches!(
        lookup(&store, &space, passage, input),
        CacheLookup::Miss
    ));

    store
        .writer()
        .submit(WriteCommand::CacheEmbeddings {
            generation,
            entries: vec![(input.to_string(), vec![0.5, 0.5, 0.5, 0.5])],
        })?
        .wait()?;

    assert!(matches!(
        lookup(&store, &space, passage, input),
        CacheLookup::Hit(_)
    ));
    let connection = raw(&test_dir);
    let vectors: i64 =
        connection.query_row("SELECT COUNT(*) FROM vector_entries", [], |row| row.get(0))?;
    assert_eq!(vectors, 0, "the cache write adds no vector entry");
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R19 (v0.6): a vector of the wrong dimension is refused, never
// cached, so a companion can never poison the cache.
#[test]
fn cache_embeddings_rejects_a_wrong_dimension() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let generation = begin_and_promote(&store, semantic_recipe(4));
    let result = store
        .writer()
        .submit(WriteCommand::CacheEmbeddings {
            generation,
            entries: vec![("wrong".to_string(), vec![1.0, 0.0])],
        })?
        .wait();
    assert!(
        result.is_err(),
        "a 2-dimensional vector in a 4-dimensional space"
    );
    let connection = raw(&test_dir);
    let rows: i64 =
        connection.query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))?;
    assert_eq!(rows, 0);
    store.shutdown()?;
    Ok(())
}
