//! End-to-end tests of the external `flat-int8-mmap` vector backend
//! (SPEC-0006-R21, R22, R24, R43; ADR-0067).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{
    BackendChoice, CancelToken, FileSet, FilenameQuery, GenerationRecipe, IndexError, LexicalQuery,
    Metric, Modality, PassageId, QueryVector, Scored, UnitFilter, UnitRef, WordStart,
};
use seeky_store::{FLAT_INT8_MMAP, ReadSnapshot, Store, StoreConfig, StoreError, WriteCommand};

fn flat_recipe(dimension: u32) -> GenerationRecipe {
    let mut recipe = semantic_recipe(dimension);
    recipe.vectors[0].backend = BackendChoice {
        backend: FLAT_INT8_MMAP.into(),
        backend_version: 1,
        config: "{\"probe_floor\":64,\"probe_multiplier\":4}".into(),
    };
    recipe.vectors[0].encoding = "int8".into();
    recipe.vectors[0].metric = Metric::Dot;
    recipe
}

fn vector(row: usize, dimension: usize) -> Vec<f32> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64 ^ (row as u64 + 1);
    (0..dimension)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f32 / (1_u64 << 53) as f32 - 0.5
        })
        .collect()
}

type SeededFlat = (TestDir, Store, Vec<(seeky_core::PassageId, Vec<f32>)>);

fn seed_flat(dimension: u32, rows: usize) -> Result<SeededFlat, Box<dyn std::error::Error>> {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(flat_recipe(dimension))?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    let root_id = add_root(&store, &root)?;
    let mut units = Vec::with_capacity(rows);
    for row in 0..rows {
        let path = root.join(format!("doc-{row}.txt"));
        write_file(
            &store,
            &root_id,
            &path,
            &format!("doc-{row}"),
            &format!("passage number {row}"),
        )?;
        let snapshot = store.read()?;
        let file = snapshot
            .file_ids_under_path(&root_id, &path)?
            .into_iter()
            .next()
            .expect("file");
        let passage = common::first_passage(&snapshot, file)?.expect("passage");
        units.push((passage, vector(row, dimension as usize)));
    }
    let snapshot = store.read()?;
    let generation = snapshot.text().expect("text generation").generation;
    let entries = units
        .iter()
        .map(|(unit, values)| {
            embedded(
                UnitRef::Passage(*unit),
                &format!("{unit:?}"),
                values.clone(),
            )
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    Ok((test_dir, store, units))
}

fn exact_top(
    units: &[(seeky_core::PassageId, Vec<f32>)],
    query: &[f32],
    limit: usize,
) -> Vec<Scored<UnitRef>> {
    let mut hits: Vec<Scored<UnitRef>> = units
        .iter()
        .map(|(unit, values)| Scored {
            unit: UnitRef::Passage(*unit),
            score: values
                .iter()
                .zip(query)
                .map(|(left, right)| left * right)
                .sum(),
        })
        .collect();
    hits.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.unit.cmp(&right.unit))
    });
    hits.truncate(limit);
    hits
}

#[test]
fn flat_int8_mmap_rescore_matches_exact_f32_top_k() -> Result<(), Box<dyn std::error::Error>> {
    // SPEC-0006-R43: the f16le second pass restores the exact top-k order.
    let dimension = 16;
    let (test_dir, store, units) = seed_flat(dimension, 120)?;
    let query_values = vector(999, dimension as usize);
    let snapshot = store.read()?;
    let index = snapshot.vector(Modality::Text)?.expect("flat vector index");
    assert_eq!(index.descriptor().backend, FLAT_INT8_MMAP);
    let query = QueryVector {
        space_key: &index.space().space_key,
        values: &query_values,
    };
    let actual = index.search(&query, UnitFilter::All, 10)?;
    let expected = exact_top(&units, &query_values, 10);
    assert_eq!(
        actual.iter().map(|hit| hit.unit).collect::<Vec<_>>(),
        expected.iter().map(|hit| hit.unit).collect::<Vec<_>>()
    );
    for (actual, expected) in actual.iter().zip(&expected) {
        assert!(
            (actual.score - expected.score).abs() < 0.01,
            "{} vs {}",
            actual.score,
            expected.score
        );
    }
    drop(snapshot);
    drop(store);
    drop(test_dir);
    Ok(())
}

#[test]
fn flat_int8_mmap_many_commits_compact_and_old_snapshot_keeps_serving()
-> Result<(), Box<dyn std::error::Error>> {
    // SPEC-0006-R9/R16/R43: segment-count compaction bounds file handles, an
    // old pinned snapshot keeps its mappings, and the new snapshot serves too.
    let dimension = 8;
    let (test_dir, store, units) = seed_flat(dimension, 4)?;
    let query_values = vector(999, dimension as usize);
    let old_snapshot = store.read()?;
    let old_index = old_snapshot.vector(Modality::Text)?.expect("flat");
    let query = QueryVector {
        space_key: &old_index.space().space_key,
        values: &query_values,
    };
    let before = old_index.search(&query, UnitFilter::All, 4)?;
    assert_eq!(before.len(), 4);

    let generation = old_snapshot.text().expect("generation").generation;
    for step in 0..64_u64 {
        let values = vector(10_000 + step as usize, dimension as usize);
        store
            .writer()
            .submit(WriteCommand::CommitEmbeddings {
                generation,
                entries: vec![embedded(
                    UnitRef::Passage(units[0].0),
                    &format!("rewrite-{step}"),
                    values,
                )],
                jobs_done: Vec::new(),
            })?
            .wait()?;
    }
    let after = old_index.search(&query, UnitFilter::All, 4)?;
    assert_eq!(
        before.iter().map(|hit| hit.unit).collect::<Vec<_>>(),
        after.iter().map(|hit| hit.unit).collect::<Vec<_>>(),
        "a pinned old snapshot keeps serving after compaction"
    );

    let components = test_dir.data_dir().join("index").join("components");
    let mut segment_count = None;
    for entry in std::fs::read_dir(&components)? {
        let path = entry?.path().join("MANIFEST.json");
        if path.is_file() {
            let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
            segment_count = Some(manifest["segments"].as_array().expect("segments").len());
        }
    }
    let segment_count = segment_count.expect("component manifest");
    assert!(
        segment_count <= 32,
        "sequential commits compact instead of creating unbounded segments: {segment_count}"
    );

    let new_snapshot = store.read()?;
    let new_index = new_snapshot.vector(Modality::Text)?.expect("flat");
    let new_query = QueryVector {
        space_key: &new_index.space().space_key,
        values: &query_values,
    };
    assert_eq!(new_index.search(&new_query, UnitFilter::All, 4)?.len(), 4);
    Ok(())
}

#[test]
fn flat_int8_mmap_conformance_sorted_bounded_deterministic()
-> Result<(), Box<dyn std::error::Error>> {
    // SPEC-0006-R21.
    let dimension = 8;
    let (_dir, store, _units) = seed_flat(dimension, 50)?;
    let query_values = vector(7, dimension as usize);
    let snapshot = store.read()?;
    let index = snapshot.vector(Modality::Text)?.expect("flat");
    let query = QueryVector {
        space_key: &index.space().space_key,
        values: &query_values,
    };
    let first = index.search(&query, UnitFilter::All, 5)?;
    let second = index.search(&query, UnitFilter::All, 5)?;
    assert_eq!(first, second);
    assert!(first.len() <= 5);
    assert!(first.iter().all(|hit| hit.score.is_finite()));
    assert!(first.windows(2).all(|pair| {
        pair[0].score > pair[1].score
            || (pair[0].score == pair[1].score && pair[0].unit < pair[1].unit)
    }));
    Ok(())
}

#[test]
fn flat_int8_mmap_conformance_pushdown_and_typed_errors() -> Result<(), Box<dyn std::error::Error>>
{
    // SPEC-0006-R22/R24: file-filter push-down, space, dimension, finiteness.
    let dimension = 8;
    let (test_dir, store, units) = seed_flat(dimension, 40)?;
    let allowed = FileSet::new(vec![seeky_core::FileId(1)]);
    let query_values = vector(3, dimension as usize);
    let snapshot = store.read()?;
    let index = snapshot.vector(Modality::Text)?.expect("flat");
    let query = QueryVector {
        space_key: &index.space().space_key,
        values: &query_values,
    };
    let pushed = index.search(&query, UnitFilter::Files(&allowed), 10)?;
    assert!(!pushed.is_empty());
    assert!(pushed.len() <= units.len());
    assert!(matches!(
        index.search(
            &QueryVector {
                space_key: "foreign",
                values: &query_values,
            },
            UnitFilter::All,
            10
        ),
        Err(seeky_core::IndexError::SpaceMismatch)
    ));
    assert!(matches!(
        index.search(
            &QueryVector {
                space_key: &index.space().space_key,
                values: &[1.0, 0.0],
            },
            UnitFilter::All,
            10
        ),
        Err(seeky_core::IndexError::DimensionMismatch { .. })
    ));
    assert!(matches!(
        index.search(
            &QueryVector {
                space_key: &index.space().space_key,
                values: &[f32::NAN; 8],
            },
            UnitFilter::All,
            10
        ),
        Err(seeky_core::IndexError::NonFiniteVector)
    ));
    drop(snapshot);
    drop(store);
    drop(test_dir);
    Ok(())
}

#[test]
fn flat_int8_mmap_corrupt_files_trigger_rebuild_from_cache()
-> Result<(), Box<dyn std::error::Error>> {
    // SPEC-0006-R19: a corrupt component is invalid, then rebuilt from SQLite.
    let dimension = 8;
    let (test_dir, store, _units) = seed_flat(dimension, 20)?;
    let location: String = {
        let connection = raw(&test_dir);
        connection.query_row(
            "SELECT location FROM index_instances WHERE backend = ?1",
            [FLAT_INT8_MMAP],
            |row| row.get(0),
        )?
    };
    let directory = test_dir.data_dir().join("index").join(location);
    let codes = std::fs::read_dir(&directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "codes")
        })
        .expect("a codes file");
    std::fs::remove_file(codes)?;
    store.shutdown()?;

    let store = open(&test_dir)?;
    assert!(!store.read()?.dense_available(), "the component is invalid");
    store.rebuild_invalid_instances()?;
    let snapshot = store.read()?;
    assert!(snapshot.dense_available(), "the rebuild restores the index");
    let index = snapshot.vector(Modality::Text)?.expect("flat");
    let query_values = vector(2, dimension as usize);
    let hits = index.search(
        &QueryVector {
            space_key: &index.space().space_key,
            values: &query_values,
        },
        UnitFilter::All,
        5,
    )?;
    assert!(!hits.is_empty());
    Ok(())
}

#[test]
fn flat_int8_mmap_rebuild_streams_20k_vectors() -> Result<(), Box<dyn std::error::Error>> {
    // Scale guard for the review's C4: a 20k-row rebuild must stream in bounded
    // batches and leave one compact, searchable component.
    let dimension = 8_u32;
    let rows = 20_000_usize;
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(flat_recipe(dimension))?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    let root_id = add_root(&store, &root)?;
    let path = root.join("big.txt");
    let content = "synthetic rebuild source";
    std::fs::write(&path, content)?;
    let passages = (0..rows)
        .map(|ordinal| {
            let text = format!("passage {ordinal}");
            seeky_store::PassageRecord {
                ordinal: ordinal as i64,
                text,
                page: None,
                start: 0,
                end: content.len() as i64,
                token_len: Some(1),
                locator: None,
                heading_path: None,
            }
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: seeky_store::FileRecord {
                root_id: root_id.clone(),
                path,
                title: "big".into(),
                ext: "txt".into(),
                size: content.len() as i64,
                modified: 0,
                modified_ns: 0,
                file_key: None,
                language: Some("en".into()),
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: content.into(),
            },
            passages,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let snapshot = store.read()?;
    let file = snapshot
        .file_ids_under_path(&root_id, &root.join("big.txt"))?
        .into_iter()
        .next()
        .expect("file");
    let stored = snapshot.passages_for_file(file)?;
    assert_eq!(stored.len(), rows);
    let generation = snapshot.text().expect("text generation").generation;
    let entries = stored
        .iter()
        .enumerate()
        .map(|(row, passage)| {
            embedded(
                UnitRef::Passage(PassageId(passage.id)),
                &format!("passage-{}", passage.id),
                vector(row, dimension as usize),
            )
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    drop(snapshot);
    let location: String = raw(&test_dir).query_row(
        "SELECT location FROM index_instances WHERE backend = ?1",
        [FLAT_INT8_MMAP],
        |row| row.get(0),
    )?;
    let directory = test_dir.data_dir().join("index").join(location);
    std::fs::remove_dir_all(&directory)?;
    store.shutdown()?;
    let store = open(&test_dir)?;
    assert!(!store.read()?.dense_available(), "the component is invalid");
    store.rebuild_invalid_instances()?;

    let snapshot = store.read()?;
    assert!(snapshot.dense_available(), "the rebuild restores the index");
    let index = snapshot.vector(Modality::Text)?.expect("flat");
    let hits = index.search(
        &QueryVector {
            space_key: &index.space().space_key,
            values: &vector(7, dimension as usize),
        },
        UnitFilter::All,
        10,
    )?;
    assert_eq!(hits.len(), 10);
    let mut manifests = 0;
    for entry in std::fs::read_dir(test_dir.data_dir().join("index").join("components"))? {
        let path = entry?.path().join("MANIFEST.json");
        if path.is_file() {
            manifests += 1;
            let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
            assert!(
                manifest["segments"].as_array().expect("segments").len() <= 16,
                "a 20k rebuild left many segments"
            );
        }
    }
    assert_eq!(manifests, 1);
    Ok(())
}

#[test]
fn flat_int8_mmap_outbox_replay_converges_after_kill() -> Result<(), Box<dyn std::error::Error>> {
    // SPEC-0006-R16/R17: replay is idempotent and leaves no outbox work.
    let dimension = 8;
    let (test_dir, store, _units) = seed_flat(dimension, 4)?;
    store.replay_outbox()?;
    store.replay_outbox()?;
    let connection = raw(&test_dir);
    let outbox: i64 =
        connection.query_row("SELECT COUNT(*) FROM index_outbox", [], |row| row.get(0))?;
    assert_eq!(outbox, 0, "every applied outbox row is pruned");
    Ok(())
}

#[test]
fn flat_int8_mmap_building_generation_promotes_after_shared_component_apply()
-> Result<(), Box<dyn std::error::Error>> {
    let dimension = 8;
    let (_dir, store, units) = seed_flat(dimension, 2)?;
    let status = store.generation_status()?;
    let active = status
        .iter()
        .find(|status| status.channel.0 == "text")
        .and_then(|status| status.active)
        .expect("active");
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(flat_recipe(dimension)))?
        .wait()?;
    let building = store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel.0 == "text")
        .and_then(|status| status.building)
        .expect("a building generation");
    assert_ne!(building, active, "a new building generation");
    // A cache-hit window: one already-embedded unit is re-committed into the
    // building generation that shares the external component.
    let entries = vec![embedded(
        UnitRef::Passage(units[0].0),
        &format!("{:?}", units[0].0),
        units[0].1.clone(),
    )];
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation: building,
            entries,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    store
        .writer()
        .submit(WriteCommand::Promote(building))?
        .wait()?;
    let status = store.generation_status()?;
    assert!(
        status.iter().any(|status| status.active == Some(building)),
        "the building generation promotes"
    );
    Ok(())
}

#[test]
fn flat_int8_mmap_deleted_units_are_absent_after_commit() -> Result<(), Box<dyn std::error::Error>>
{
    // SPEC-0006-R21: a deleted unit is not returned by a later snapshot.
    let dimension = 8;
    let (_dir, store, units) = seed_flat(dimension, 10)?;
    let deleted = units[0].0;
    let file = {
        let connection = raw(&_dir);
        connection.query_row(
            "SELECT file_id FROM passages WHERE id = ?1",
            [deleted.0],
            |row| row.get::<_, i64>(0),
        )?
    };
    store
        .writer()
        .submit(WriteCommand::DeleteFile(seeky_core::FileId(file)))?
        .wait()?;
    let snapshot = store.read()?;
    let index = snapshot.vector(Modality::Text)?.expect("flat");
    let query_values = vector(0, dimension as usize);
    let hits = index.search(
        &QueryVector {
            space_key: &index.space().space_key,
            values: &query_values,
        },
        UnitFilter::All,
        10,
    )?;
    assert!(hits.iter().all(|hit| hit.unit != UnitRef::Passage(deleted)));
    drop(snapshot);
    drop(store);
    Ok(())
}

// SPEC-0006-R37/R43: garbage collection removes a retired generation's
// component directory even when a search already cached its mappings. On
// Windows an open `Mmap` blocks the unlink with `PermissionDenied`, so the
// process-wide snapshot cache is invalidated before the directory is removed.
#[test]
fn collect_garbage_deletes_cached_mmap_generation_on_windows()
-> Result<(), Box<dyn std::error::Error>> {
    let (test_dir, store, units) = seed_flat(8, 2)?;
    let active = |store: &Store| {
        store
            .generation_status()
            .expect("status")
            .into_iter()
            .find(|status| status.channel.0 == "text")
            .and_then(|status| status.active)
            .expect("an active generation")
    };
    let first = active(&store);
    // One search maps the component; dropping the snapshot leaves only the
    // process-wide cache holding the mappings.
    {
        let snapshot = store.read()?;
        let index = snapshot.vector(Modality::Text)?.expect("flat");
        let values = vector(999, 8);
        let query = QueryVector {
            space_key: &index.space().space_key,
            values: &values,
        };
        assert_eq!(index.search(&query, UnitFilter::All, 2)?.len(), 2);
    }
    let retired_location: String = raw(&test_dir).query_row(
        "SELECT i.location FROM index_instances i
         JOIN generation_components gc ON gc.instance_id = i.id
         WHERE gc.generation_id = ?1 AND i.kind = 'vector' AND i.location != 'sqlite'",
        [first.0],
        |row| row.get(0),
    )?;
    let retired_dir = test_dir.data_dir().join("index").join(&retired_location);
    assert!(retired_dir.is_dir(), "the retired component exists");

    // A second generation in its own space retires the first on promotion.
    store.ensure_text_generation(flat_recipe(12))?;
    let building = store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel.0 == "text")
        .and_then(|status| status.building)
        .expect("a building generation");
    let entries = units
        .iter()
        .map(|(unit, _)| {
            embedded(
                UnitRef::Passage(*unit),
                &format!("{unit:?}"),
                vector(unit.0 as usize, 12),
            )
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation: building,
            entries,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    store
        .writer()
        .submit(WriteCommand::Promote(building))?
        .wait()?;
    store
        .writer()
        .submit(WriteCommand::CollectGarbage)?
        .wait()?;

    assert_eq!(active(&store), building, "the new generation serves");
    assert!(
        !retired_dir.exists(),
        "the retired component directory is deleted even though its mappings were cached: {}",
        retired_dir.display()
    );
    // The mappings a search cached must be gone with it: a leftover handle
    // keeps the swept segment files allocated on Windows even after their
    // names disappear, which is what made the leak invisible in file listings.
    let cached = seeky_store::cached_snapshot_directories()
        .into_iter()
        .filter(|directory| directory == &retired_dir)
        .count();
    assert_eq!(
        cached, 0,
        "the collected component's cached mappings are released"
    );
    store.shutdown()?;
    Ok(())
}

#[test]
fn store_begin_generation_and_rebuild_preserve_configured_probe_width()
-> Result<(), Box<dyn std::error::Error>> {
    // SPEC-0006-R43 / ADR-0067: custom probe_multiplier and probe_floor survive
    // generation creation, embedding commits, rebuilds, and reopens.
    let dimension = 8;
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let mut recipe = flat_recipe(dimension);
    recipe.vectors[0].backend.config = "{\"probe_floor\":128,\"probe_multiplier\":8}".into();
    store.ensure_text_generation(recipe)?;

    let location: String = raw(&test_dir).query_row(
        "SELECT location FROM index_instances WHERE backend = ?1",
        [FLAT_INT8_MMAP],
        |row| row.get(0),
    )?;
    let directory = test_dir.data_dir().join("index").join(location);
    let manifest_path = directory.join("MANIFEST.json");
    let read_probe = |path: &std::path::Path| -> Result<(u64, u64), Box<dyn std::error::Error>> {
        let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        let multiplier = manifest["probe_multiplier"]
            .as_u64()
            .expect("probe_multiplier");
        let floor = manifest["probe_floor"].as_u64().expect("probe_floor");
        Ok((multiplier, floor))
    };

    assert_eq!(
        read_probe(&manifest_path)?,
        (8, 128),
        "begin_generation writes the configured probe width into MANIFEST.json"
    );

    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    let root_id = add_root(&store, &root)?;
    let path = root.join("doc-0.txt");
    write_file(&store, &root_id, &path, "doc-0", "probe width passage")?;
    let snapshot = store.read()?;
    let file = snapshot
        .file_ids_under_path(&root_id, &path)?
        .into_iter()
        .next()
        .expect("file");
    let passage = common::first_passage(&snapshot, file)?.expect("passage");
    let generation = snapshot.text().expect("text generation").generation;
    drop(snapshot);

    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries: vec![embedded(
                UnitRef::Passage(passage),
                "passage-0",
                vector(0, dimension as usize),
            )],
            jobs_done: Vec::new(),
        })?
        .wait()?;
    assert_eq!(
        read_probe(&manifest_path)?,
        (8, 128),
        "committing embeddings preserves the configured probe width"
    );

    // Rebuild from SQLite after removing the component directory.
    std::fs::remove_dir_all(&directory)?;
    store.shutdown()?;
    let store = open(&test_dir)?;
    assert!(!store.read()?.dense_available(), "the component is invalid");
    store.rebuild_invalid_instances()?;
    assert_eq!(
        read_probe(&manifest_path)?,
        (8, 128),
        "rebuilding the component preserves the configured probe width"
    );

    let snapshot = store.read()?;
    let index = snapshot.vector(Modality::Text)?.expect("flat");
    let query_values = vector(0, dimension as usize);
    let hits = index.search(
        &QueryVector {
            space_key: &index.space().space_key,
            values: &query_values,
        },
        UnitFilter::All,
        5,
    )?;
    assert_eq!(hits.len(), 1);
    drop(snapshot);

    // A stale manifest with default probe width is healed on the next commit
    // when opened via `FlatInt8MmapWriter::open_with_probe`.
    store.shutdown()?;
    let mut stale: serde_json::Value = serde_json::from_slice(&std::fs::read(&manifest_path)?)?;
    stale["probe_multiplier"] = serde_json::json!(4);
    stale["probe_floor"] = serde_json::json!(64);
    std::fs::write(&manifest_path, serde_json::to_vec(&stale)?)?;

    let store = open(&test_dir)?;
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries: vec![embedded(
                UnitRef::Passage(passage),
                "passage-0-updated",
                vector(1, dimension as usize),
            )],
            jobs_done: Vec::new(),
        })?
        .wait()?;
    assert_eq!(
        read_probe(&manifest_path)?,
        (8, 128),
        "open_with_probe updates a stale manifest's probe width on the next commit"
    );
    store.shutdown()?;
    Ok(())
}

/// The names of the vector files of a component.
fn vector_files(directory: &std::path::Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.starts_with('v') {
            names.push(name);
        }
    }
    Ok(names)
}

// SPEC-0006-R46/R79: a commit that merges lets go of the segments that it
// replaced before it deletes their files, although it keeps the other ones
// mapped. Windows may remove the name of a mapped file, but never lets its
// content be cut: a second name for each file shows whether it is still mapped.
#[test]
fn a_retired_segment_is_let_go_before_the_sweep() -> Result<(), Box<dyn std::error::Error>> {
    let dimension = 8;
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(flat_recipe(dimension))?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    let root_id = add_root(&store, &root)?;
    let mut units = Vec::new();
    for row in 0..40 {
        let path = root.join(format!("doc-{row}.txt"));
        write_file(&store, &root_id, &path, &format!("doc-{row}"), "a passage")?;
        let snapshot = store.read()?;
        let file = snapshot.file_ids_under_path(&root_id, &path)?[0];
        units.push(common::first_passage(&snapshot, file)?.expect("passage"));
    }
    let generation = store.read()?.text().expect("generation").generation;
    let values = vector(999, dimension as usize);
    let directory = component_directory(&test_dir)?;
    let links = test_dir.join("links");
    std::fs::create_dir_all(&links)?;
    // One segment of eight rows, which stays, then one of one row each.
    let batches = std::iter::once(&units[..8]).chain(units[8..].chunks(1));
    let mut committed = 0;
    for batch in batches {
        let entries = batch
            .iter()
            .map(|unit| {
                embedded(
                    UnitRef::Passage(*unit),
                    &format!("{unit:?}"),
                    vector(unit.0 as usize, dimension as usize),
                )
            })
            .collect();
        store
            .writer()
            .submit(WriteCommand::CommitEmbeddings {
                generation,
                entries,
                jobs_done: Vec::new(),
            })?
            .wait()?;
        committed += batch.len();
        for name in vector_files(&links)? {
            if !directory.join(&name).exists() {
                std::fs::File::create(links.join(&name))
                    .map_err(|error| format!("{name} is deleted and still mapped: {error}"))?;
                std::fs::remove_file(links.join(&name))?;
            }
        }
        for name in vector_files(&directory)? {
            if !links.join(&name).exists() {
                std::fs::hard_link(directory.join(&name), links.join(&name))?;
            }
        }
        // The search maps every segment, and the cache keeps them.
        let snapshot = store.read()?;
        let index = snapshot.vector(Modality::Text)?.expect("flat");
        let query = QueryVector {
            space_key: &index.space().space_key,
            values: &values,
        };
        assert_eq!(index.search(&query, UnitFilter::All, 40)?.len(), committed);
    }
    assert!(segment_count(&directory)? < 33, "a merge happened");
    assert!(directory.join("v0.codes").exists(), "one segment stayed");
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R78: a stopped read says that it was cancelled, never that an index
// is broken or not there, and the next snapshot reads as before.
#[test]
fn a_cancelled_snapshot_says_cancelled_and_a_new_one_serves()
-> Result<(), Box<dyn std::error::Error>> {
    let dimension = 8;
    let (_test_dir, store, units) = seed_flat(dimension, 8)?;
    let values = vector(999, dimension as usize);
    let passages: Vec<PassageId> = units.iter().map(|(unit, _)| *unit).collect();
    let words = LexicalQuery::of_words("passage number", WordStart::Never);
    let names = [
        FilenameQuery::scored("doc"),
        FilenameQuery::substring("doc"),
    ];
    let read = |snapshot: &ReadSnapshot| -> Result<Vec<usize>, IndexError> {
        let vectors = snapshot.vector(Modality::Text).unwrap().expect("flat");
        let query = QueryVector {
            space_key: &vectors.space().space_key,
            values: &values,
        };
        let text = snapshot.lexical().unwrap().expect("lexical");
        let filenames = snapshot.filename().unwrap().expect("filename");
        Ok(vec![
            text.search(&words, UnitFilter::All, 8)?.passages.len(),
            filenames.search(&names[0], UnitFilter::All, 8)?.files.len(),
            filenames.search(&names[1], UnitFilter::All, 8)?.files.len(),
            vectors.search(&query, UnitFilter::All, 8)?.len(),
        ])
    };

    let token = CancelToken::new();
    let snapshot = store.read()?;
    snapshot.cancel_with(&token)?;
    let before = read(&snapshot)?;
    assert_eq!(before, [8, 8, 8, 8]);
    token.cancel();

    let text = snapshot.lexical()?.expect("lexical");
    let filenames = snapshot.filename()?.expect("filename");
    let vectors = snapshot.vector(Modality::Text)?.expect("flat");
    let query = QueryVector {
        space_key: &vectors.space().space_key,
        values: &values,
    };
    let stopped = [
        text.search(&words, UnitFilter::All, 8).err(),
        filenames.search(&names[0], UnitFilter::All, 8).err(),
        filenames.search(&names[1], UnitFilter::All, 8).err(),
        vectors.search(&query, UnitFilter::All, 8).err(),
    ];
    for error in stopped {
        assert!(matches!(error, Some(IndexError::Cancelled)), "{error:?}");
    }
    let hydrated = snapshot.hydrate_passages(&passages);
    assert!(
        matches!(hydrated, Err(StoreError::Cancelled)),
        "{hydrated:?}"
    );
    drop(snapshot);

    assert_eq!(read(&store.read()?)?, before);
    store.shutdown()?;
    Ok(())
}

fn open_deferred(test_dir: &TestDir) -> Result<Store, StoreError> {
    Store::open(
        StoreConfig {
            defer_checks: true,
            ..config(test_dir)
        },
        disk(),
    )
}

/// The directory of the only flat component, below the data directory.
fn component_directory(
    test_dir: &TestDir,
) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let location: String = raw(test_dir).query_row(
        "SELECT location FROM index_instances WHERE backend = ?1",
        [FLAT_INT8_MMAP],
        |row| row.get(0),
    )?;
    Ok(test_dir.data_dir().join("index").join(location))
}

fn segment_count(directory: &std::path::Path) -> Result<usize, Box<dyn std::error::Error>> {
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.join("MANIFEST.json"))?)?;
    Ok(manifest["segments"].as_array().expect("segments").len())
}

/// Flip one bit of the oldest codes file; its length stays the same.
fn flip_one_bit(directory: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.join("MANIFEST.json"))?)?;
    let codes = directory.join(manifest["segments"][0]["codes"].as_str().expect("codes"));
    let mut bytes = std::fs::read(&codes)?;
    *bytes.last_mut().expect("a payload") ^= 1;
    std::fs::write(&codes, bytes)?;
    Ok(())
}

/// Embed one passage again, once per step; every commit adds a segment.
fn rewrite(
    store: &Store,
    unit: PassageId,
    dimension: usize,
    steps: std::ops::Range<usize>,
) -> Result<(), Box<dyn std::error::Error>> {
    let generation = store.read()?.text().expect("generation").generation;
    for step in steps {
        store
            .writer()
            .submit(WriteCommand::CommitEmbeddings {
                generation,
                entries: vec![embedded(
                    UnitRef::Passage(unit),
                    &format!("rewrite-{step}"),
                    vector(10_000 + step, dimension),
                )],
                jobs_done: Vec::new(),
            })?
            .wait()?;
    }
    Ok(())
}

// SPEC-0006-R61: the open looks at names and lengths; a wrong checksum is found
// afterwards and costs a rebuild from the stored vectors.
#[test]
fn damaged_segment_is_invalidated_in_the_background() -> Result<(), Box<dyn std::error::Error>> {
    let (test_dir, store, units) = seed_flat(8, 20)?;
    let query = vector(999, 8);
    let before = vector_hits(&store.read()?, &query, 5)?;
    store.shutdown()?;
    flip_one_bit(&component_directory(&test_dir)?)?;

    let store = open_deferred(&test_dir)?;
    assert!(store.read()?.dense_available(), "the open reads no payload");
    let report = store.run_deferred_checks(|| {})?;
    assert!(report.finished);
    assert_eq!(report.rebuilt, 1);
    let snapshot = store.read()?;
    assert!(snapshot.dense_available());
    assert_eq!(vector_hits(&snapshot, &query, 5)?, before);
    assert_eq!(units.len(), 20);
    drop(snapshot);
    store.shutdown()?;

    let store = open_deferred(&test_dir)?;
    assert_eq!(
        store.run_deferred_checks(|| {})?.rebuilt,
        0,
        "repaired once"
    );
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R61: a merge would copy the damaged rows into a new file with a
// fresh checksum, so none runs before the checksums are compared.
#[test]
fn segments_are_not_merged_before_their_checksums_pass() -> Result<(), Box<dyn std::error::Error>> {
    let (test_dir, store, units) = seed_flat(8, 4)?;
    rewrite(&store, units[0].0, 8, 0..24)?;
    store.shutdown()?;
    let directory = component_directory(&test_dir)?;
    flip_one_bit(&directory)?;

    let store = open_deferred(&test_dir)?;
    rewrite(&store, units[0].0, 8, 24..48)?;
    assert!(
        segment_count(&directory)? > 32,
        "unchecked segments are left as they are"
    );
    assert_eq!(store.run_deferred_checks(|| {})?.rebuilt, 1, "still found");

    rewrite(&store, units[0].0, 8, 48..96)?;
    assert!(segment_count(&directory)? <= 32, "merging is back");
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R19, R61: `GENERATION.json` is written after the component's own
// manifest, so a kill between the two leaves it naming merged-away files.
#[test]
fn stale_generation_file_is_not_damage() -> Result<(), Box<dyn std::error::Error>> {
    let (test_dir, store, units) = seed_flat(8, 4)?;
    let generation_file = {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(test_dir.data_dir().join("index"))? {
            let path = entry?.path().join("GENERATION.json");
            if path.is_file() && std::fs::read_to_string(&path)?.contains(".codes") {
                found.push(path);
            }
        }
        assert_eq!(found.len(), 1, "one generation names the component");
        found.remove(0)
    };
    let old = std::fs::read(&generation_file)?;
    rewrite(&store, units[0].0, 8, 0..64)?;
    store.shutdown()?;
    std::fs::write(&generation_file, &old)?;

    let store = open(&test_dir)?;
    assert!(store.read()?.dense_available(), "checked inside the open");
    store.shutdown()?;
    std::fs::write(&generation_file, &old)?;
    let store = open_deferred(&test_dir)?;
    assert!(store.read()?.dense_available());
    assert_eq!(store.run_deferred_checks(|| {})?.rebuilt, 0);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R17, R61: vectors committed on unchecked pages stay in the outbox
// and reach the segments before the signal.
#[test]
fn outbox_replay_waits_for_the_page_check() -> Result<(), Box<dyn std::error::Error>> {
    let (test_dir, store, units) = seed_flat(8, 4)?;
    store.shutdown()?;
    std::fs::remove_file(test_dir.data_dir().join(".clean-shutdown"))?;
    let directory = component_directory(&test_dir)?;
    let segments = segment_count(&directory)?;

    let store = open_deferred(&test_dir)?;
    rewrite(&store, units[0].0, 8, 0..2)?;
    let outbox = || -> i64 {
        raw(&test_dir)
            .query_row("SELECT COUNT(*) FROM index_outbox", [], |row| row.get(0))
            .expect("outbox")
    };
    assert!(outbox() > 0, "nothing is applied before the check");
    assert_eq!(segment_count(&directory)?, segments);
    store.run_deferred_checks(|| assert_eq!(outbox(), 0, "applied before the signal"))?;
    assert!(segment_count(&directory)? > segments);
    let rewritten = vector(10_001, 8);
    assert_eq!(
        vector_hits(&store.read()?, &rewritten, 1)?[0].0,
        units[0].0.0,
        "the last vector is served"
    );
    store.shutdown()?;
    Ok(())
}
