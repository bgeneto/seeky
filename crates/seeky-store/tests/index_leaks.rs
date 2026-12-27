//! Index rows never outlive their passages.
//!
//! A vector entry or a lexical FTS row whose passage is gone is a leak: the
//! single-root coverage count reported more passages embedded than exist
//! ("12,750 of 11,841"), and because passage ids are reused once the highest
//! rows are deleted, a new passage could inherit a dead passage's vector or
//! lexical terms. Every path that deletes passages removes their index rows,
//! a late embedding for a vanished passage is dropped, and open repairs a
//! store an older build already leaked into.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{PassageId, UnitRef};
use seeky_store::{OcrCommit, OcrPageRecord, OcrPassageRecord, StoreError, WriteCommand};

/// Passage vector entries whose passage no longer exists.
fn orphan_vectors(test_dir: &TestDir) -> i64 {
    raw(test_dir)
        .query_row(
            "SELECT COUNT(*) FROM vector_entries ve
             WHERE ve.unit_kind = 'passage'
               AND NOT EXISTS (SELECT 1 FROM passages p WHERE p.id = ve.unit_id)",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn count(test_dir: &TestDir, sql: &str) -> i64 {
    raw(test_dir).query_row(sql, [], |row| row.get(0)).unwrap()
}

/// Rows in every in-SQLite lexical FTS table (its `_docsize` shadow).
fn lexical_rows(test_dir: &TestDir) -> Vec<i64> {
    let connection = raw(test_dir);
    let tables: Vec<String> = connection
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name LIKE 'lexical\\_fts\\_%\\_docsize' ESCAPE '\\'",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(!tables.is_empty(), "the store has a lexical table");
    tables
        .iter()
        .map(|table| {
            connection
                .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })
                .unwrap()
        })
        .collect()
}

fn passage_rows(
    store: &seeky_store::Store,
    root: &str,
    path: &std::path::Path,
) -> Vec<(i64, String)> {
    let snapshot = store.read().unwrap();
    let file = snapshot
        .file_ids_under_path(root, path)
        .unwrap()
        .into_iter()
        .next()
        .expect("file row");
    snapshot
        .passages_for_file(file)
        .unwrap()
        .into_iter()
        .map(|passage| (passage.id, passage.text))
        .collect()
}

fn embed(store: &seeky_store::Store, passages: &[(i64, String)]) -> TestResult {
    let generation = store.read()?.text().expect("text generation").generation;
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries: passages
                .iter()
                .map(|(id, text)| {
                    embedded(
                        UnitRef::Passage(PassageId(*id)),
                        text,
                        vec![1.0, 0.0, 0.0, 0.0],
                    )
                })
                .collect(),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    Ok(())
}

/// A semantic store with one root holding one embedded three-passage file.
fn seeded()
-> Result<(TestDir, seeky_store::Store, String, std::path::PathBuf), Box<dyn std::error::Error>> {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let path = test_dir.join("corpus").join("notes.txt");
    write_file(
        &store,
        &root,
        &path,
        "notes",
        "alpha line\nbeta line\ngamma line",
    )?;
    let passages = passage_rows(&store, &root, &path);
    assert_eq!(passages.len(), 3);
    embed(&store, &passages)?;
    Ok((test_dir, store, root, path))
}

#[test]
fn removing_a_root_deletes_its_vectors_and_lexical_rows() -> TestResult {
    let (test_dir, store, root, _) = seeded()?;
    assert_eq!(count(&test_dir, "SELECT COUNT(*) FROM vector_entries"), 3);

    store
        .writer()
        .submit(WriteCommand::RemoveRoot { id: root })?
        .wait()?;

    assert_eq!(count(&test_dir, "SELECT COUNT(*) FROM passages"), 0);
    assert_eq!(
        count(&test_dir, "SELECT COUNT(*) FROM vector_entries"),
        0,
        "no vector outlives the removed root"
    );
    assert!(
        lexical_rows(&test_dir).iter().all(|rows| *rows == 0),
        "no lexical row outlives the removed root: {:?}",
        lexical_rows(&test_dir)
    );
    Ok(())
}

// SPEC-0007-R42: a watcher can report a directory removal without an event
// for each descendant. The similarly named sibling still belongs in the index.
#[test]
fn removing_a_directory_drops_child_files_and_pending_jobs() -> TestResult {
    let (test_dir, store, root, sibling) = seeded()?;
    let child = test_dir.join("corpus").join("notes").join("child.txt");
    write_file(&store, &root, &child, "child", "delta line")?;
    embed(&store, &passage_rows(&store, &root, &child))?;
    let child_rel = "notes/child.txt";
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
            root_id: root.clone(),
            rel_path: seeky_core::RelPath::from(child_rel),
            lane: seeky_core::Lane::Fast,
            trigger: seeky_core::JobTrigger::Watcher,
            priority: seeky_core::BAND_WATCHER,
            generation: seeky_core::GenerationId(0),
            enqueued_at_ms: 0,
        }]))?
        .wait()?;
    assert_eq!(count(&test_dir, "SELECT COUNT(*) FROM vector_entries"), 4);
    store
        .writer()
        .submit(WriteCommand::RemovePath {
            root_id: root.clone(),
            rel_path: "notes".into(),
        })?
        .wait()?;
    store.shutdown()?;
    let store = open(&test_dir)?;
    let snapshot = store.read()?;
    assert!(snapshot.file_id_by_rel_path(&root, child_rel)?.is_none());
    assert_eq!(passage_rows(&store, &root, &sibling).len(), 3);
    assert!(
        snapshot
            .ready_jobs(seeky_core::Lane::Fast, None, 1)?
            .is_empty()
    );
    assert_eq!(count(&test_dir, "SELECT COUNT(*) FROM vector_entries"), 3);
    assert!(lexical_rows(&test_dir).iter().all(|rows| *rows == 3));
    Ok(())
}

#[test]
fn a_late_embedding_for_a_replaced_passage_is_dropped() -> TestResult {
    let (test_dir, store, root, path) = seeded()?;
    let stale = passage_rows(&store, &root, &path);
    // The file changes: its passages are replaced by new rows.
    write_file(&store, &root, &path, "notes", "delta line\nepsilon line")?;
    let current = passage_rows(&store, &root, &path);
    assert!(
        current
            .iter()
            .all(|(id, _)| stale.iter().all(|(old, _)| old != id))
    );

    // A batch embedded from the old rows lands afterwards.
    embed(&store, &stale)?;

    assert_eq!(
        orphan_vectors(&test_dir),
        0,
        "the vanished passages get no vector"
    );
    let coverage = store.root_coverage()?;
    assert_eq!(coverage[0].passages_total, 2);
    assert_eq!(coverage[0].passages_embedded, 0);
    Ok(())
}

#[test]
fn replacing_ocr_text_deletes_the_old_passage_vectors() -> TestResult {
    let (test_dir, store, root, path) = seeded()?;
    let file_id = store
        .read()?
        .file_ids_under_path(&root, &path)?
        .into_iter()
        .next()
        .expect("file row")
        .0;
    let ocr = |text: &str, raster: u8| OcrCommit {
        file_id,
        engine_id: "ocr/test".to_string(),
        engine_revision: "1".to_string(),
        preprocessing_version: 1,
        outcome: "ocred".to_string(),
        pages_total: 1,
        pages_ocred: 1,
        pages: vec![OcrPageRecord {
            page: 1,
            mean_confidence: Some(0.9),
            raster_sha256: [raster; 32],
            text_sha256: [raster.wrapping_add(1); 32],
            characters: 7,
        }],
        passages: vec![OcrPassageRecord {
            page: 1,
            text: text.to_string(),
        }],
        version: seeky_core::FileSignature {
            size: 0,
            modified_ns: 0,
        },
        confirmed_pages: Vec::new(),
        expected_row: None,
        replaced_pages: Vec::new(),
        doc_context: None,
    };
    store
        .writer()
        .submit(WriteCommand::CommitOcr(ocr("scanned", 1)))?
        .wait()?;
    let ocr_passages: Vec<(i64, String)> = passage_rows(&store, &root, &path)
        .into_iter()
        .filter(|(_, text)| text == "scanned")
        .collect();
    assert_eq!(ocr_passages.len(), 1);
    embed(&store, &ocr_passages)?;

    // A second OCR run replaces page 1.
    store
        .writer()
        .submit(WriteCommand::CommitOcr(ocr("rescanned", 2)))?
        .wait()?;

    assert_eq!(
        orphan_vectors(&test_dir),
        0,
        "the replaced OCR passage keeps no vector"
    );
    // The new passage may reuse the replaced row's id; it must not inherit
    // the vector of the text it replaced.
    let connection = raw(&test_dir);
    let mut statement = connection
        .prepare(
            "SELECT p.text_zstd FROM vector_entries ve
             JOIN passages p ON p.id = ve.unit_id AND ve.unit_kind = 'passage'",
        )
        .unwrap();
    let embedded: Vec<String> = statement
        .query_map([], |row| row.get::<_, Vec<u8>>(0))
        .unwrap()
        .map(|row| {
            let compressed = row.unwrap();
            zstd::bulk::decompress(&compressed, 8 * 1024 * 1024)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .unwrap_or_default()
        })
        .collect();
    assert!(
        embedded.iter().all(|text| text != "rescanned"),
        "the new OCR text is not embedded until the semantic lane embeds it"
    );
    Ok(())
}

#[test]
fn open_repairs_rows_an_older_build_leaked() -> TestResult {
    let (test_dir, store, root, _) = seeded()?;
    drop(store);
    // What the old root removal did: the cascade dropped files and passages
    // and left every vector entry and lexical row behind.
    raw(&test_dir).execute("DELETE FROM roots WHERE id = ?1", [&root])?;
    assert_eq!(orphan_vectors(&test_dir), 3);
    assert!(lexical_rows(&test_dir).iter().any(|rows| *rows > 0));

    let store = open(&test_dir)?;
    drop(store);

    assert_eq!(orphan_vectors(&test_dir), 0, "open prunes leaked vectors");
    assert!(
        lexical_rows(&test_dir).iter().all(|rows| *rows == 0),
        "open rebuilds a lexical table that holds dead rows: {:?}",
        lexical_rows(&test_dir)
    );
    Ok(())
}

#[test]
fn repaired_store_reports_coverage_within_its_passages() -> TestResult {
    let (test_dir, store, root, path) = seeded()?;
    drop(store);
    // A leaked vector on a passage id that no longer exists.
    let connection = raw(&test_dir);
    let instance: i64 = connection.query_row(
        "SELECT instance_id FROM vector_entries LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    connection.execute(
        "INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
         VALUES (?1, 'passage', 999999, x'00')",
        [instance],
    )?;
    drop(connection);

    let store = open(&test_dir)?;
    let coverage = store.root_coverage()?;
    assert_eq!(coverage[0].passages_total, 3);
    assert_eq!(coverage[0].passages_embedded, 3, "never more than exist");
    let _ = (root, path);
    Ok(())
}

#[test]
fn a_superseded_batch_leaves_its_job_pending() -> TestResult {
    let (test_dir, store, root, path) = seeded()?;
    let generation = store.read()?.text().expect("text generation").generation;
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
            root_id: root.clone(),
            rel_path: seeky_core::RelPath::from("notes.txt"),
            lane: seeky_core::Lane::Semantic,
            trigger: seeky_core::JobTrigger::Watcher,
            priority: seeky_core::BAND_BULK,
            generation,
            enqueued_at_ms: 1,
        }]))?
        .wait()?;
    let job: i64 =
        raw(&test_dir).query_row("SELECT id FROM jobs WHERE lane = 'semantic'", [], |row| {
            row.get(0)
        })?;
    let stale = passage_rows(&store, &root, &path);
    write_file(&store, &root, &path, "notes", "delta line\nepsilon line")?;

    // The lane's batch, embedded from the replaced rows, completes the job. The
    // commit of the file gave that job a new number, so the batch finds none of
    // its own (SPEC-0009-R40).
    let refused = store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries: stale
                .iter()
                .map(|(id, text)| {
                    embedded(
                        UnitRef::Passage(PassageId(*id)),
                        text,
                        vec![1.0, 0.0, 0.0, 0.0],
                    )
                })
                .collect(),
            jobs_done: vec![seeky_core::JobId(job)],
        })?
        .wait();
    assert!(matches!(refused, Err(StoreError::StaleJob)), "{refused:?}");

    let state: String = raw(&test_dir).query_row(
        "SELECT state FROM jobs WHERE lane = 'semantic'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(
        state, "pending",
        "the file's current passages still need embedding"
    );
    assert_eq!(orphan_vectors(&test_dir), 0);
    Ok(())
}

#[test]
fn invalid_companion_vector_rolls_back_all_job_completions() -> TestResult {
    let (test_dir, store, root, path) = seeded()?;
    let second_path = path.with_file_name("second.txt");
    write_file(&store, &root, &second_path, "second", "one more passage")?;
    let generation = store.read()?.text().expect("text generation").generation;
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(
            ["notes.txt", "second.txt"]
                .into_iter()
                .map(|name| seeky_core::NewJob {
                    root_id: root.clone(),
                    rel_path: seeky_core::RelPath::from(name),
                    lane: seeky_core::Lane::Semantic,
                    trigger: seeky_core::JobTrigger::Watcher,
                    priority: seeky_core::BAND_BULK,
                    generation,
                    enqueued_at_ms: 1,
                })
                .collect(),
        ))?
        .wait()?;
    let snapshot = store.read()?;
    let jobs: Vec<_> = ["notes.txt", "second.txt"]
        .into_iter()
        .map(|name| {
            snapshot
                .job_row(&root, name, seeky_core::Lane::Semantic, generation)
                .expect("read job")
                .expect("job")
                .id
        })
        .collect();
    drop(snapshot);
    let entries = [(path, vec![1.0, 0.0, 0.0, 0.0]), (second_path, vec![1.0])]
        .into_iter()
        .flat_map(|(path, vector)| {
            passage_rows(&store, &root, &path)
                .into_iter()
                .map(move |(id, text)| {
                    embedded(UnitRef::Passage(PassageId(id)), &text, vector.clone())
                })
        })
        .collect();
    let before = store.root_coverage()?;
    assert!(
        store
            .writer()
            .submit(WriteCommand::CommitEmbeddings {
                generation,
                entries,
                jobs_done: jobs,
            })?
            .wait()
            .is_err()
    );
    assert_eq!(store.root_coverage()?, before);
    let pending: i64 = raw(&test_dir).query_row(
        "SELECT COUNT(*) FROM jobs WHERE lane = 'semantic' AND state = 'pending'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(pending, 2);
    Ok(())
}

#[test]
fn file_commits_during_building_generation_do_not_corrupt_shared_lexical_fts() -> TestResult {
    let (test_dir, store, root, path) = seeded()?;
    // Start a building semantic generation with a new vector dimension that shares
    // the active generation's SQLite lexical FTS5 instance.
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(semantic_recipe(8)))?
        .wait()?;

    let added = path.with_file_name("during_rebuild.txt");
    write_file(
        &store,
        &root,
        &added,
        "during_rebuild",
        "obsidian beacon\ncobalt lantern",
    )?;
    // Update an existing file (triggers delete_file + insert into shared FTS)
    write_file(
        &store,
        &root,
        &path,
        "notes",
        "alpha line\nbeta updated line",
    )?;
    // Delete the newly added file while the building generation still shares FTS
    let added_id = store
        .read()?
        .file_ids_under_path(&root, &added)?
        .into_iter()
        .next()
        .expect("added file id");
    store
        .writer()
        .submit(WriteCommand::DeleteFile(added_id))?
        .wait()?;

    let connection = raw(&test_dir);
    let tables: Vec<String> = connection
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name LIKE 'lexical\\_fts\\_%' ESCAPE '\\'
               AND name NOT LIKE '%\\_data' ESCAPE '\\'
               AND name NOT LIKE '%\\_idx' ESCAPE '\\'
               AND name NOT LIKE '%\\_docsize' ESCAPE '\\'
               AND name NOT LIKE '%\\_config' ESCAPE '\\'",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    assert_eq!(tables.len(), 1, "active and building share one lexical FTS");
    let shared_links: i64 = connection.query_row(
        "SELECT COUNT(*) FROM generation_components gc
         JOIN generations g ON g.id = gc.generation_id
         JOIN index_instances i ON i.id = gc.instance_id
         WHERE g.state IN ('active', 'building') AND i.kind = 'lexical'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(
        shared_links, 2,
        "both generations reference the shared lexical instance"
    );
    for table in &tables {
        // rank=1 verifies FTS5 index consistency against the external content table (`passages`).
        connection.execute(
            &format!("INSERT INTO \"{table}\"(\"{table}\", rank) VALUES('integrity-check', 1)"),
            [],
        )?;
        let term_hits: i64 = connection.query_row(
            &format!("SELECT COUNT(*) FROM \"{table}\" WHERE \"{table}\" MATCH 'updated'"),
            [],
            |row| row.get(0),
        )?;
        assert_eq!(term_hits, 1, "each passage must appear once in shared FTS");
    }
    let passages = count(&test_dir, "SELECT COUNT(*) FROM passages");
    assert_eq!(lexical_rows(&test_dir), vec![passages]);
    let hits = lexical_ids(&store.read()?, "updated", 10)?;
    assert_eq!(hits.len(), 1);

    // Also check that after abandoning the building generation and deleting `notes.txt`,
    // no ghost postings remain in the shared FTS table!
    let building_gen: i64 = connection.query_row(
        "SELECT id FROM generations WHERE state = 'building'",
        [],
        |row| row.get(0),
    )?;
    store
        .writer()
        .submit(WriteCommand::Abandon(seeky_core::GenerationId(
            building_gen,
        )))?
        .wait()?;
    let notes_id = store
        .read()?
        .file_ids_under_path(&root, &path)?
        .into_iter()
        .next()
        .expect("notes file id");
    store
        .writer()
        .submit(WriteCommand::DeleteFile(notes_id))?
        .wait()?;
    for table in &tables {
        connection.execute(
            &format!("INSERT INTO \"{table}\"(\"{table}\", rank) VALUES('integrity-check', 1)"),
            [],
        )?;
        let ghost_hits: i64 = connection.query_row(
            &format!("SELECT COUNT(*) FROM \"{table}\" WHERE \"{table}\" MATCH 'updated'"),
            [],
            |row| row.get(0),
        )?;
        assert_eq!(
            ghost_hits, 0,
            "deleted file must leave zero ghost FTS postings"
        );
    }
    let passages = count(&test_dir, "SELECT COUNT(*) FROM passages");
    assert_eq!(lexical_rows(&test_dir), vec![passages]);
    assert!(lexical_ids(&store.read()?, "updated", 10)?.is_empty());
    Ok(())
}

#[test]
fn commit_embeddings_ignores_vanished_companion_job() -> TestResult {
    let (test_dir, store, root, path) = seeded()?;
    let second_path = path.with_file_name("second.txt");
    write_file(&store, &root, &second_path, "second", "companion passage")?;
    let generation = store.read()?.text().expect("text generation").generation;
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(
            ["notes.txt", "second.txt"]
                .into_iter()
                .map(|name| seeky_core::NewJob {
                    root_id: root.clone(),
                    rel_path: seeky_core::RelPath::from(name),
                    lane: seeky_core::Lane::Semantic,
                    trigger: seeky_core::JobTrigger::Watcher,
                    priority: seeky_core::BAND_BULK,
                    generation,
                    enqueued_at_ms: 1,
                })
                .collect(),
        ))?
        .wait()?;
    let head_job = store
        .read()?
        .job_row(&root, "notes.txt", seeky_core::Lane::Semantic, generation)?
        .expect("head job");
    let comp_job = store
        .read()?
        .job_row(&root, "second.txt", seeky_core::Lane::Semantic, generation)?
        .expect("companion job");
    let head_passages = passage_rows(&store, &root, &path);

    // Finish the companion job early so it is no longer pending when the batch commits.
    store
        .writer()
        .submit(WriteCommand::FinishJob {
            id: comp_job.id,
            outcome: seeky_core::JobOutcome::Skipped {
                reason: seeky_core::JobErrorKind::Vanished,
            },
        })?
        .wait()?;

    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries: head_passages
                .iter()
                .map(|(id, text)| {
                    embedded(
                        UnitRef::Passage(PassageId(*id)),
                        text,
                        vec![1.0, 0.0, 0.0, 0.0],
                    )
                })
                .collect(),
            jobs_done: vec![head_job.id, comp_job.id],
        })?
        .wait()?;

    let head_state: String = raw(&test_dir).query_row(
        "SELECT state FROM jobs WHERE id = ?1",
        [head_job.id.0],
        |row| row.get(0),
    )?;
    assert_eq!(
        head_state, "done",
        "vanished companion must not abort the surviving head job's CommitEmbeddings savepoint"
    );
    Ok(())
}
