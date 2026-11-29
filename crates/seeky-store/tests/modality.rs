//! Modality, channel, and per-modality-instance tests (SPEC-0006-R25-R29).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{
    BackendChoice, ChannelId, GenerationConflict, GenerationId, GenerationRecipe, Metric, Modality,
    SpaceRecipe, StoreError, UnitRef, VectorChoice,
};
use seeky_store::{BackendOpenCounts, Store, TestHooks, WriteCommand};

/// Achannel-scoped recipe with only image vectors (R26).
fn visual_recipe(dimension: u32) -> GenerationRecipe {
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: ChannelId::visual(),
        space: Some(SpaceRecipe {
            space_id: "visual/space".into(),
            model_id: "visual/model".into(),
            revision: "r1".into(),
            dimension,
            tokenizer_revision: String::new(),
            input_recipe_version: seeky_store::TEXT_INPUT_RECIPE_VERSION,
            parity_group: "pg-visual".into(),
            image_preprocessing: Some("img-v1".into()),
        }),
        chunking_key: None,
        lexical: None,
        filename: None,
        vectors: vec![VectorChoice {
            modality: Modality::Image,
            backend: BackendChoice {
                backend: "exact-f32".into(),
                backend_version: 1,
                config: "{}".into(),
            },
            encoding: "f32le".into(),
            metric: Metric::Dot,
        }],
    }
}

/// The text recipe plus one image vector instance (unified model, §5.4).
fn unified_recipe(dimension: u32) -> GenerationRecipe {
    let mut recipe = semantic_recipe(dimension);
    recipe.vectors.push(VectorChoice {
        modality: Modality::Image,
        backend: BackendChoice {
            backend: "exact-f32".into(),
            backend_version: 1,
            config: "{}".into(),
        },
        encoding: "f32le".into(),
        metric: Metric::Dot,
    });
    recipe
}

fn begin_and_promote(store: &Store, recipe: GenerationRecipe) -> GenerationId {
    let channel = recipe.channel.clone();
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(recipe))
        .unwrap()
        .wait()
        .unwrap();
    let status = store.generation_status().unwrap();
    let building = status
        .iter()
        .find(|status| status.channel == channel)
        .and_then(|status| status.building)
        .expect("a building generation");
    store
        .writer()
        .submit(WriteCommand::Promote(building))
        .unwrap()
        .wait()
        .unwrap();
    building
}

fn insert_visual_unit(test_dir: &TestDir, file_id: i64, id: i64) {
    let connection = raw(test_dir);
    let root_id: String = connection
        .query_row("SELECT id FROM roots ORDER BY id LIMIT 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    connection
        .execute(
            "INSERT OR IGNORE INTO files(
               id, doc_id, root_id, rel_path, path, title, ext, size, modified,
               modified_ns, status, indexed_at
             ) VALUES (?1, 'visual-doc', ?2, 'a.png', '/a.png', 'a', 'png', 1, 0, 0,
                       'indexed', 0)",
            rusqlite::params![file_id, root_id],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO visual_units(
               id, file_id, ordinal, kind, locator, width, height, content_hash
             ) VALUES (?1, ?2, 0, 'image', '{\"kind\":\"page\",\"page\":1}', 2, 2, x'0102')",
            rusqlite::params![id, file_id],
        )
        .unwrap();
}

// SPEC-0006-R25
#[test]
fn text_channel_always_exists() -> TestResult {
    let test_dir = TestDir::new()?;
    {
        let store = open(&test_dir)?;
        let channels: Vec<String> = store
            .generation_status()?
            .into_iter()
            .map(|status| status.channel.0)
            .collect();
        assert!(channels.contains(&"text".to_string()));
    }
    // A reopen keeps it, and the text channel always has an active generation.
    let store = open(&test_dir)?;
    let text = store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel == ChannelId::text())
        .expect("text channel");
    assert!(text.active.is_some());
    let connection = raw(&test_dir);
    let modalities: String = connection
        .query_row(
            "SELECT modalities FROM channels WHERE id = 'text'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(modalities, "[\"text\"]");
    Ok(())
}

// SPEC-0006-R25
#[test]
fn visual_units_empty_without_image_channel() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    // A text-only semantic generation does not create an image channel.
    store.ensure_text_generation(semantic_recipe(4))?;
    let connection = raw(&test_dir);
    let units: i64 = connection
        .query_row("SELECT COUNT(*) FROM visual_units", [], |row| row.get(0))
        .unwrap();
    assert_eq!(units, 0);
    let image_channels: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM channels WHERE modalities LIKE '%image%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(image_channels, 0);
    Ok(())
}

// SPEC-0006-R25
#[test]
fn hydrated_units_carry_modality_and_locator() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    write_file(&store, &root_id, &corpus.join("a.txt"), "a", "alpha beta")?;
    {
        let connection = raw(&test_dir);
        connection
            .execute(
                "UPDATE passages SET locator = '{\"kind\":\"page\",\"page\":7}' WHERE id = 1",
                [],
            )
            .unwrap();
    }
    let snapshot = store.read()?;
    let contexts = seeky_core::Hydration::hydrate(&snapshot, &[seeky_core::PassageId(1)])?;
    assert_eq!(contexts.len(), 1);
    assert_eq!(contexts[0].modality, Modality::Text);
    assert_eq!(
        contexts[0].locator,
        Some(seeky_core::Locator::Page { page: 7 })
    );
    drop(snapshot);

    // A malformed stored locator is a typed corruption, never a panic.
    {
        let connection = raw(&test_dir);
        connection
            .execute("UPDATE passages SET locator = 'not json' WHERE id = 1", [])
            .unwrap();
    }
    let snapshot = store.read()?;
    assert!(matches!(
        seeky_core::Hydration::hydrate(&snapshot, &[seeky_core::PassageId(1)]),
        Err(StoreError::Corrupt {
            component: seeky_core::StoreComponent::Index
        })
    ));
    Ok(())
}

// SPEC-0006-R26
fn assert_component_required(
    store: &Store,
    recipe: GenerationRecipe,
    expected: seeky_core::IndexKind,
) {
    let error = store
        .writer()
        .submit(WriteCommand::BeginGeneration(recipe))
        .unwrap()
        .wait()
        .expect_err("the text channel must own the missing component");
    assert!(
        matches!(
            error,
            StoreError::GenerationConflict(GenerationConflict::ComponentRequired {
                component,
                ..
            }) if component == expected
        ),
        "unexpected {error:?}"
    );
}

// SPEC-0006-R26
#[test]
fn text_generation_requires_lexical_and_filename() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;

    let mut without_lexical = semantic_recipe(4);
    without_lexical.lexical = None;
    assert_component_required(&store, without_lexical, seeky_core::IndexKind::Lexical);

    let mut without_filename = semantic_recipe(4);
    without_filename.filename = None;
    assert_component_required(&store, without_filename, seeky_core::IndexKind::Filename);

    // An embedding text generation must own a text-modality vector instance.
    let mut without_text_vector = semantic_recipe(4);
    without_text_vector.vectors.clear();
    assert_component_required(&store, without_text_vector, seeky_core::IndexKind::Vector);

    // A lexical-only text generation (no embedding space) has no vector to
    // require and is still accepted; it owns lexical and filename only.
    let mut lexical_only = semantic_recipe(4);
    lexical_only.space = None;
    lexical_only.vectors.clear();
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(lexical_only))?
        .wait()?;
    let connection = raw(&test_dir);
    let vectors: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM index_instances i
             JOIN generation_components gc ON gc.instance_id = i.id
             JOIN generations g ON g.id = gc.generation_id
             WHERE g.state = 'building' AND i.kind = 'vector'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(vectors, 0);
    let lexical: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM index_instances i
             JOIN generation_components gc ON gc.instance_id = i.id
             JOIN generations g ON g.id = gc.generation_id
             WHERE g.state = 'building' AND i.kind IN ('lexical', 'filename')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(lexical, 2);
    Ok(())
}

// SPEC-0006-R26
#[test]
fn one_active_and_one_building_per_channel() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    // Start a fresh building generation so the building index is exercised.
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(semantic_recipe(8)))
        .unwrap()
        .wait()
        .unwrap();
    let connection = raw(&test_dir);
    // A second active generation of the same channel violates the partial index.
    assert!(
        connection
            .execute(
                "INSERT INTO generations(
                   channel_id, state, recipe, recipe_key, retained, created_at
                 ) VALUES ('text', 'active', '{}', 'rk-dup', 0, 0)",
                [],
            )
            .is_err(),
        "one active generation per channel"
    );
    assert!(
        connection
            .execute(
                "INSERT INTO generations(
                   channel_id, state, recipe, recipe_key, retained, created_at
                 ) VALUES ('text', 'building', '{}', 'rk-dup', 0, 0)",
                [],
            )
            .is_err(),
        "one building generation per channel"
    );
    // A different channel may have its own building generation.
    connection
        .execute(
            "INSERT INTO channels(id, modalities, created_at) VALUES ('visual', '[\"text\",\"image\"]', 0)",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO generations(
               channel_id, state, recipe, recipe_key, retained, created_at
             ) VALUES ('visual', 'building', '{}', 'rk-visual', 0, 0)",
            [],
        )
        .unwrap();
    Ok(())
}

// SPEC-0006-R26
#[test]
fn non_text_generation_rejects_lexical_component() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let mut recipe = visual_recipe(4);
    recipe.lexical = semantic_recipe(4).lexical;
    let error = store
        .writer()
        .submit(WriteCommand::BeginGeneration(recipe))
        .unwrap()
        .wait()
        .expect_err("a visual generation may not own a lexical index");
    assert!(
        matches!(
            error,
            StoreError::GenerationConflict(GenerationConflict::ComponentNotAllowed {
                component: seeky_core::IndexKind::Lexical,
                ..
            })
        ),
        "unexpected {error:?}"
    );
    Ok(())
}

// SPEC-0006-R27
#[test]
fn vector_hits_never_mix_modalities() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    write_file(&store, &root_id, &corpus.join("a.txt"), "a", "alpha beta")?;
    insert_visual_unit(&test_dir, 900, 900);
    let generation = store.ensure_text_generation(unified_recipe(4))?;
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries: vec![
                common::embedded(
                    seeky_core::UnitRef::Passage(seeky_core::PassageId(1)),
                    "alpha beta",
                    vec![1.0, 0.0, 0.0, 0.0],
                ),
                common::embedded(
                    seeky_core::UnitRef::Visual(seeky_core::VisualUnitId(900)),
                    "visual-unit-900",
                    vec![0.0, 1.0, 0.0, 0.0],
                ),
            ],
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let snapshot = store.read()?;
    let text = snapshot
        .vector(Modality::Text)?
        .expect("text vector instance");
    let hits = text
        .search(
            &seeky_core::QueryVector {
                space_key: text.space().space_key.as_str(),
                values: &[1.0, 0.0, 0.0, 0.0],
            },
            seeky_core::UnitFilter::All,
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert!(matches!(hits[0].unit, UnitRef::Passage(_)));
    assert!(hits.iter().all(|hit| hit.unit.modality() == Modality::Text));
    let text_space = text.space().space_key.clone();
    drop(snapshot);

    let snapshot = store.read()?;
    let image = snapshot
        .vector(Modality::Image)?
        .expect("image vector instance");
    let hits = image
        .search(
            &seeky_core::QueryVector {
                space_key: image.space().space_key.as_str(),
                values: &[0.0, 1.0, 0.0, 0.0],
            },
            seeky_core::UnitFilter::All,
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert!(matches!(hits[0].unit, UnitRef::Visual(_)));
    assert!(
        hits.iter()
            .all(|hit| hit.unit.modality() == Modality::Image)
    );
    // The two instances share the space but never the stored vectors.
    assert_eq!(text_space, image.space().space_key);
    Ok(())
}

// SPEC-0006-R28
#[test]
fn text_query_opens_no_image_instance() -> TestResult {
    let test_dir = TestDir::new()?;
    {
        let store = open(&test_dir)?;
        store.ensure_text_generation(unified_recipe(4))?;
    }
    let counts = std::sync::Arc::new(BackendOpenCounts::default());
    let hooks = TestHooks {
        backend_counts: Some(std::sync::Arc::clone(&counts)),
        ..TestHooks::default()
    };
    let store = open_with(&test_dir, hooks)?;
    let snapshot = store.read()?;
    // The text query path: lexical, filename, and the text instance only.
    assert!(snapshot.lexical().unwrap().is_some());
    assert!(snapshot.filename().unwrap().is_some());
    assert!(snapshot.vector(Modality::Text).unwrap().is_some());
    assert_eq!(counts.vector_opens(), vec![Modality::Text]);
    assert_eq!(counts.lexical_opens(), 1);
    assert_eq!(counts.filename_opens(), 1);
    // An explicit image query opens the image instance (counter works).
    assert!(snapshot.vector(Modality::Image).unwrap().is_some());
    assert_eq!(counts.vector_opens(), vec![Modality::Text, Modality::Image]);
    Ok(())
}

fn channel_state(test_dir: &TestDir, channel: &str) -> (GenerationId, Vec<(i64, String, i64)>) {
    let connection = raw(test_dir);
    let generation: i64 = connection
        .query_row(
            "SELECT id FROM generations WHERE channel_id = ?1 AND state = 'active'",
            [channel],
            |row| row.get(0),
        )
        .unwrap();
    let mut statement = connection
        .prepare(
            "SELECT i.id, i.state, i.units FROM index_instances i
             JOIN generation_components gc ON gc.instance_id = i.id
             WHERE gc.generation_id = ?1 ORDER BY i.id",
        )
        .unwrap();
    let instances = statement
        .query_map([generation], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    (GenerationId(generation), instances)
}

// SPEC-0006-R29
#[test]
fn rebuilding_text_channel_leaves_visual_channel_untouched() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let visual = begin_and_promote(&store, visual_recipe(4));
    let visual_state = channel_state(&test_dir, "visual");
    let visual_manifest = read_generation_manifest(&test_dir, visual)?;
    let text_before = channel_state(&test_dir, "text");
    let text_manifest_before = read_generation_manifest(&test_dir, text_before.0)?;

    // Rebuild the text channel with another space.
    let mut recipe = semantic_recipe(8);
    recipe.space.as_mut().expect("space").revision = "r2".into();
    let rebuilt = begin_and_promote(&store, recipe);
    assert_ne!(rebuilt, text_before.0);
    assert_eq!(channel_state(&test_dir, "visual"), visual_state);
    assert_eq!(
        read_generation_manifest(&test_dir, visual)?,
        visual_manifest,
        "the visual generation file is untouched"
    );
    assert_eq!(
        read_generation_manifest(&test_dir, text_before.0)?,
        text_manifest_before,
        "the retired text generation is not rewritten"
    );

    // The converse: rebuild the visual channel and leave the text channel alone.
    let text_state = channel_state(&test_dir, "text");
    let text_manifest = read_generation_manifest(&test_dir, rebuilt)?;
    let mut visual_recipe = visual_recipe(8);
    visual_recipe.space.as_mut().expect("space").revision = "r2".into();
    let visual2 = begin_and_promote(&store, visual_recipe);
    assert_ne!(visual2, visual);
    assert_eq!(channel_state(&test_dir, "text"), text_state);
    assert_eq!(
        read_generation_manifest(&test_dir, rebuilt)?,
        text_manifest,
        "the text generation file is untouched"
    );
    Ok(())
}

fn read_generation_manifest(
    test_dir: &TestDir,
    generation: GenerationId,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    Ok(std::fs::read(
        test_dir
            .data_dir()
            .join("index")
            .join(format!("gen-{}", generation.0))
            .join("GENERATION.json"),
    )?)
}
