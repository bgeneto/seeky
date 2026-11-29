//! Generation-instance recovery tests (SPEC-0006-R19).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::UnavailableReason;
use seeky_store::{SearchStore, StoreError};

fn instance_state(test_dir: &TestDir, kind: &str) -> (String, i64) {
    let connection = raw(test_dir);
    let (state, applied): (String, i64) = connection
        .query_row(
            "SELECT state, applied_through FROM index_instances
             WHERE kind = ?1 AND location = 'sqlite' ORDER BY id LIMIT 1",
            [kind],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    (state, applied)
}

#[test]
fn missing_instance_is_marked_invalid() -> TestResult {
    // SPEC-0006-R19: an external instance without its directory is invalid.
    let test_dir = TestDir::new()?;
    let instance = {
        let store = open(&test_dir)?;
        store.ensure_text_generation(semantic_recipe(4))?;
        install_external_vector_instance(&test_dir, &store)?
    };
    // Remove the component directory the row points at.
    let location: String = {
        let connection = raw(&test_dir);
        connection
            .query_row(
                "SELECT location FROM index_instances WHERE id = ?1",
                [instance],
                |row| row.get(0),
            )
            .unwrap()
    };
    std::fs::remove_dir_all(test_dir.data_dir().join("index").join(location))?;

    let store = open(&test_dir)?;
    let state: String = {
        let connection = raw(&test_dir);
        connection
            .query_row(
                "SELECT state FROM index_instances WHERE id = ?1",
                [instance],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(state, "invalid");
    // The text channel still serves its lexical and filename components.
    let snapshot = store.read()?;
    assert!(snapshot.text().expect("text").lexical.is_ready());
    assert!(snapshot.text().expect("text").filename.is_ready());
    Ok(())
}

#[test]
fn instance_ahead_of_db_is_invalid() -> TestResult {
    // SPEC-0006-R19: `applied_through` beyond `commit_seq` is refused.
    let test_dir = TestDir::new()?;
    {
        let store = open(&test_dir)?;
        let corpus = test_dir.join("corpus");
        std::fs::create_dir_all(&corpus)?;
        let root_id = add_root(&store, &corpus)?;
        write_file(
            &store,
            &root_id,
            &corpus.join("a.txt"),
            "alpha",
            "alpha beta",
        )?;
    }
    {
        let connection = raw(&test_dir);
        connection
            .execute(
                "UPDATE index_instances SET applied_through = 900 WHERE kind = 'lexical'",
                [],
            )
            .unwrap();
    }
    let store = open(&test_dir)?;
    let (state, _) = instance_state(&test_dir, "lexical");
    assert_eq!(state, "invalid");
    let snapshot = store.read()?;
    // The lexical retriever is unavailable, and the error is typed.
    assert!(matches!(
        snapshot.text().expect("text").lexical,
        seeky_store::Retriever::Unavailable(UnavailableReason::Corrupt)
    ));
    let error = snapshot
        .bm25_filtered("\"alpha\"*", 10, None)
        .expect_err("an invalid lexical instance is unavailable");
    assert!(
        matches!(error, StoreError::Index(_)),
        "unexpected {error:?}"
    );
    Ok(())
}

#[test]
fn checksum_mismatch_is_invalid() -> TestResult {
    // SPEC-0006-R19: a GENERATION.json checksum that does not match the file.
    let test_dir = TestDir::new()?;
    let (generation, instance, location) = {
        let store = open(&test_dir)?;
        store.ensure_text_generation(semantic_recipe(4))?;
        let instance = install_external_vector_instance(&test_dir, &store)?;
        let connection = raw(&test_dir);
        let generation: i64 = connection
            .query_row(
                "SELECT generation_id FROM generation_components WHERE instance_id = ?1",
                [instance],
                |row| row.get(0),
            )
            .unwrap();
        let location: String = connection
            .query_row(
                "SELECT location FROM index_instances WHERE id = ?1",
                [instance],
                |row| row.get(0),
            )
            .unwrap();
        (generation, instance, location)
    };
    let build_key = location.trim_start_matches("components/").to_string();
    // A manifest that records the real bytes.
    let real = std::fs::read(
        test_dir
            .data_dir()
            .join("index")
            .join(&location)
            .join("data.bin"),
    )?;
    write_manifest(&test_dir, generation, &[(build_key, real.clone())])?;
    // Rewrite the file so the checksum no longer matches.
    std::fs::write(
        test_dir
            .data_dir()
            .join("index")
            .join(&location)
            .join("data.bin"),
        b"tampered bytes",
    )?;
    let store = open(&test_dir)?;
    let state: String = {
        let connection = raw(&test_dir);
        connection
            .query_row(
                "SELECT state FROM index_instances WHERE id = ?1",
                [instance],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(state, "invalid");
    let _ = store;
    Ok(())
}

#[test]
fn lexical_serves_while_vector_instance_rebuilds() -> TestResult {
    // SPEC-0006-R19 (integration): the other retrievers keep serving.
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    {
        let store = open(&test_dir)?;
        store.ensure_text_generation(semantic_recipe(4))?;
        let root_id = add_root(&store, &corpus)?;
        write_file_with_vector(
            &store,
            &root_id,
            &corpus.join("a.txt"),
            "alpha",
            "alpha beta",
            vec![1.0, 0.0, 0.0, 0.0],
        )?;
        assert!(store.read()?.dense_available());
    }
    {
        let connection = raw(&test_dir);
        connection
            .execute(
                "UPDATE index_instances SET applied_through = 500 WHERE kind = 'vector'",
                [],
            )
            .unwrap();
    }
    let store = open(&test_dir)?;
    let snapshot = store.read()?;
    assert!(
        !snapshot.dense_available(),
        "the vector instance is invalid"
    );
    assert_eq!(snapshot.bm25_filtered("\"alpha\"*", 10, None)?.len(), 1);
    assert_eq!(
        snapshot.filename_chunks_filtered("alpha", 10, None)?.len(),
        1
    );
    Ok(())
}
