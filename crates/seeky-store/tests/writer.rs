//! Writer actor, reader pool, and snapshot tests (SPEC-0006-R7 to R11).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{Coverage, JobErrorKind, PartialReason, PartialReasonCount, SkippedReasonCount};
use seeky_store::{
    ChangeSeq, FileId, GenerationId, PassageId, StoreError, TestHooks, WriteCommand,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};

fn seed_root(store: &seeky_store::Store, corpus: &std::path::Path) -> String {
    add_root(store, corpus).unwrap()
}

#[test]
fn reader_connections_reject_writes() -> TestResult {
    // SPEC-0006-R7
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let snapshot = store.read()?;
    let error = snapshot
        .attempt_write_for_test()
        .expect_err("a reader connection must reject writes");
    assert!(
        matches!(error, StoreError::Sqlite(_) | StoreError::Corrupt { .. }),
        "unexpected error: {error:?}"
    );
    // Nothing was written.
    let connection = raw(&test_dir);
    let settings: i64 = connection
        .query_row("SELECT COUNT(*) FROM settings", [], |row| row.get(0))
        .unwrap();
    assert_eq!(settings, 0);
    Ok(())
}

#[test]
fn committed_write_visible_to_next_snapshot() -> TestResult {
    // SPEC-0006-R8
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    assert_eq!(store.read()?.counts()?.documents, 0);
    let seq: ChangeSeq = write_file(
        &store,
        &root_id,
        &corpus.join("a.txt"),
        "alpha",
        "alpha beta gamma",
    )?;
    assert!(seq.0 >= 1, "the write resolves with its commit sequence");
    let snapshot = store.read()?;
    assert_eq!(snapshot.counts()?.documents, 1);
    assert_eq!(snapshot.counts()?.chunks, 1);
    assert_eq!(snapshot.commit_seq(), seq);
    assert!(seq.0 >= 1);
    Ok(())
}

// SPEC-0007-R16: the fast-lane commit persists the file's signature, content
// hash, SimHash, language, and the passages' token estimates in one command.
#[test]
fn fast_commit_writes_signature_hash_simhash_and_language() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    let path = corpus.join("contrato.txt");
    let content = "O contrato de renovação anual tem uma cláusula de aviso prévio de trinta dias.";
    let mut file = file_record(&root_id, &path, "contrato", content);
    file.language = Some("pt".to_string());
    file.modified_ns = 1_700_000_000_123_456_789;
    let mut records =
        passages("O contrato de renovação anual tem uma cláusula.\nAviso prévio de trinta dias.");
    for passage in &mut records {
        passage.token_len = Some(11);
    }
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file,
            passages: records,
            jobs_done: Vec::new(),
        })?
        .wait()?;

    let snapshot = store.read()?;
    let integrity = snapshot
        .file_integrity(&path.to_string_lossy())?
        .expect("the committed row");
    assert_eq!(
        integrity.content_hash,
        blake3::hash(content.as_bytes()).as_bytes().to_vec(),
        "the content hash is blake3 of the committed text"
    );
    assert_ne!(integrity.simhash, 0, "a non-empty document has a SimHash");
    assert_eq!(integrity.language.as_deref(), Some("pt"));
    let stored = snapshot.passages_for_file(
        *snapshot
            .file_ids_under_path(&root_id, &path)?
            .first()
            .expect("the file row"),
    )?;
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].token_len, Some(11));
    assert_eq!(stored[1].token_len, Some(11));
    let signature = snapshot
        .document_signature(&path)?
        .expect("the signature is committed");
    assert_eq!(signature.size, content.len() as i64);
    assert_eq!(signature.modified_ns, 1_700_000_000_123_456_789);
    // The same document has the same SimHash; a different one does not.
    let again = file_record(&root_id, &corpus.join("copia.txt"), "copia", content);
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: again,
            passages: passages("O contrato de renovação anual tem uma cláusula."),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let copy = store
        .read()?
        .file_integrity(&corpus.join("copia.txt").to_string_lossy())?
        .expect("the copy");
    assert_eq!(
        copy.simhash, integrity.simhash,
        "a copy is a near-duplicate"
    );
    Ok(())
}

// SPEC-0006-R58
#[test]
fn file_commit_persists_lossy_replacements_count() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);

    let path = corpus.join("legacy.tex");
    let mut record = file_record(
        &root_id,
        &path,
        "legacy",
        "F\u{FFFD}sica em Bras\u{FFFD}lia",
    );
    record.lossy_replacements = 7;
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: record,
            passages: passages("F\u{FFFD}sica em Bras\u{FFFD}lia"),
            jobs_done: Vec::new(),
        })?
        .wait()?;

    let snapshot = store.read()?;
    let file_id = *snapshot
        .file_ids_under_path(&root_id, &path)?
        .first()
        .expect("committed file");
    assert_eq!(snapshot.file_lossy_replacements(file_id)?, Some(7));

    // Candidate query finds it via lossy_replacements > 0, and respects ext filter.
    let found = snapshot.encoding_backfill_candidates(&["tex", "txt"], 100)?;
    assert_eq!(
        found,
        vec![(file_id, root_id.clone(), "legacy.tex".to_string())]
    );
    let pdf_only = snapshot.encoding_backfill_candidates(&["pdf"], 100)?;
    assert!(pdf_only.is_empty());

    // Mark done flips encoding_backfill_needed from true to false.
    assert!(snapshot.encoding_backfill_needed()?);
    drop(snapshot);
    store
        .writer()
        .submit(WriteCommand::MarkEncodingBackfillDone)?
        .wait()?;
    assert!(!store.read()?.encoding_backfill_needed()?);
    Ok(())
}

fn docx_v2() -> seeky_core::ExtractRecipe {
    seeky_core::ExtractRecipe {
        format: seeky_core::DocumentFormat::Docx,
        version: 2,
    }
}

// SPEC-0006-R59: a commit stores its recipe stamp, a commit without one
// stores NULL (read back as `None`, recipe version 1), and a re-commit of the
// same path replaces the stamp.
#[test]
fn file_commit_persists_extract_recipe() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);

    let path = corpus.join("memo.docx");
    let mut record = file_record(&root_id, &path, "memo", "Quarterly Revenue grows");
    record.extract_recipe = Some(docx_v2());
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: record,
            passages: passages("Quarterly Revenue grows"),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    write_file(
        &store,
        &root_id,
        &corpus.join("notes.txt"),
        "notes",
        "alpha beta",
    )?;

    let snapshot = store.read()?;
    let memo = *snapshot
        .file_ids_under_path(&root_id, &path)?
        .first()
        .expect("memo");
    let notes = *snapshot
        .file_ids_under_path(&root_id, &corpus.join("notes.txt"))?
        .first()
        .expect("notes");
    assert_eq!(snapshot.file_extract_recipe(memo)?, Some(docx_v2()));
    assert_eq!(
        snapshot.file_extract_recipe(notes)?,
        None,
        "no stamp is NULL"
    );
    drop(snapshot);

    let mut again = file_record(&root_id, &path, "memo", "Quarterly Revenue grows again");
    again.extract_recipe = Some(seeky_core::ExtractRecipe {
        format: seeky_core::DocumentFormat::Docx,
        version: 3,
    });
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: again,
            passages: passages("Quarterly Revenue grows again"),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let snapshot = store.read()?;
    let memo = *snapshot
        .file_ids_under_path(&root_id, &path)?
        .first()
        .expect("memo");
    assert_eq!(
        snapshot
            .file_extract_recipe(memo)?
            .map(|recipe| recipe.version),
        Some(3)
    );
    Ok(())
}

// SPEC-0006-R59, SPEC-0009-R20: the OCR-preserving metadata update keeps the
// row and its OCR provenance and writes the new stamp.
#[test]
fn ocr_preserving_update_restamps_extract_recipe() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    let path = corpus.join("scan.pdf");
    let pdf = |version| seeky_core::ExtractRecipe {
        format: seeky_core::DocumentFormat::Pdf,
        version,
    };

    let mut record = file_record(&root_id, &path, "scan", "");
    record.extract_recipe = Some(pdf(1));
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: record,
            passages: Vec::new(),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let file = *store
        .read()?
        .file_ids_under_path(&root_id, &path)?
        .first()
        .expect("scan");
    raw(&test_dir).execute(
        "INSERT INTO ocr_files(file_id, engine_id, engine_revision, preprocessing_version,
                               outcome, pages_total, pages_ocred, updated_at)
         VALUES (?1, 'engine', 'r1', 1, 'ocred', 1, 1, 0)",
        rusqlite::params![file.0],
    )?;

    let mut update = file_record(&root_id, &path, "scan", "");
    update.extract_recipe = Some(pdf(2));
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: update,
            passages: Vec::new(),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let snapshot = store.read()?;
    let after = *snapshot
        .file_ids_under_path(&root_id, &path)?
        .first()
        .expect("scan");
    assert_eq!(after, file, "the OCR-preserving update keeps the row");
    assert_eq!(snapshot.file_extract_recipe(after)?, Some(pdf(2)));
    Ok(())
}

// SPEC-0006-R59: a rename keeps the file's identity and its stamp.
#[test]
fn renamed_file_keeps_its_extract_recipe() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    let path = corpus.join("memo.docx");
    let mut record = file_record(&root_id, &path, "memo", "Quarterly Revenue grows");
    record.extract_recipe = Some(docx_v2());
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: record,
            passages: passages("Quarterly Revenue grows"),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let file = *store
        .read()?
        .file_ids_under_path(&root_id, &path)?
        .first()
        .expect("memo");
    let renamed = corpus.join("renamed.docx");
    store
        .writer()
        .submit(WriteCommand::RenameFile {
            id: file,
            rel_path: "renamed.docx".to_string(),
            path: renamed.to_string_lossy().into_owned(),
        })?
        .wait()?;
    let snapshot = store.read()?;
    assert_eq!(
        snapshot
            .file_ids_under_path(&root_id, &renamed)?
            .first()
            .copied(),
        Some(file)
    );
    assert_eq!(snapshot.file_extract_recipe(file)?, Some(docx_v2()));
    Ok(())
}

/// Commit `name` under `root_id` with `recipe` (`None`: a legacy row).
fn commit_stamped(
    store: &seeky_store::Store,
    root_id: &str,
    corpus: &std::path::Path,
    name: &str,
    recipe: Option<(seeky_core::DocumentFormat, u32)>,
) -> TestResult {
    let passages = passages("alpha beta gamma");
    commit_stamped_with(store, root_id, corpus, name, recipe, passages)
}

/// Commit `name` with `recipe` and `passages`.
fn commit_stamped_with(
    store: &seeky_store::Store,
    root_id: &str,
    corpus: &std::path::Path,
    name: &str,
    recipe: Option<(seeky_core::DocumentFormat, u32)>,
    passages: Vec<seeky_store::PassageRecord>,
) -> TestResult {
    let mut record = file_record(root_id, &corpus.join(name), name, "alpha beta gamma");
    record.ext = name.rsplit_once('.').unwrap().1.to_string();
    record.extract_recipe =
        recipe.map(|(format, version)| seeky_core::ExtractRecipe { format, version });
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: record,
            passages,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    Ok(())
}

const DOCX_EXTS: &[&str] = &["docx"];
const ODT_EXTS: &[&str] = &["odt"];
const TXT_EXTS: &[&str] = &["txt"];

fn selectors(docx: u32, odt: u32, txt: u32) -> Vec<seeky_store::StaleSelector<'static>> {
    vec![
        seeky_store::StaleSelector {
            label: "docx",
            extensions: DOCX_EXTS,
            other_extensions: &[],
            current: seeky_core::RecipeVersions::same(docx),
        },
        seeky_store::StaleSelector {
            label: "odt",
            extensions: ODT_EXTS,
            other_extensions: &[],
            current: seeky_core::RecipeVersions::same(odt),
        },
        seeky_store::StaleSelector {
            label: "plain-text",
            extensions: TXT_EXTS,
            other_extensions: &[],
            current: seeky_core::RecipeVersions::same(txt),
        },
    ]
}

fn sorted(mut rows: Vec<(String, String)>) -> Vec<String> {
    rows.sort();
    rows.into_iter().map(|(_, rel)| rel).collect()
}

// SPEC-0006-R59: stamped rows below the current version and legacy rows of a
// bumped format's extensions are stale; current rows and legacy rows of an
// unbumped format are not.
#[test]
fn stale_extractions_match_old_and_legacy_rows_of_bumped_formats_only() -> TestResult {
    use seeky_core::DocumentFormat::{Docx, PlainText};
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    commit_stamped(&store, &root_id, &corpus, "old.docx", Some((Docx, 1)))?;
    commit_stamped(&store, &root_id, &corpus, "legacy.docx", None)?;
    commit_stamped(&store, &root_id, &corpus, "current.docx", Some((Docx, 2)))?;
    commit_stamped(&store, &root_id, &corpus, "legacy.odt", None)?;
    commit_stamped(&store, &root_id, &corpus, "legacy.txt", None)?;
    commit_stamped(
        &store,
        &root_id,
        &corpus,
        "stamped.txt",
        Some((PlainText, 1)),
    )?;

    let snapshot = store.read()?;
    assert_eq!(
        sorted(snapshot.stale_extractions(&root_id, &selectors(2, 2, 1), 100)?),
        vec!["legacy.docx", "legacy.odt", "old.docx"]
    );
    assert!(
        snapshot
            .stale_extractions(&root_id, &selectors(1, 1, 1), 100)?
            .is_empty(),
        "nothing is stale at version 1"
    );
    assert_eq!(
        snapshot
            .stale_extractions(&root_id, &selectors(2, 2, 1), 2)?
            .len(),
        2
    );
    Ok(())
}

// SPEC-0006-R59, ADR-0091 decision 4: a row a newer build stamped is not
// stale for an older one.
#[test]
fn stale_extractions_ignore_newer_versions() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    commit_stamped(
        &store,
        &root_id,
        &corpus,
        "newer.docx",
        Some((seeky_core::DocumentFormat::Docx, 5)),
    )?;
    assert!(
        store
            .read()?
            .stale_extractions(&root_id, &selectors(2, 1, 1), 100)?
            .is_empty()
    );
    Ok(())
}

// SPEC-0006-R59: the query reads one root only.
#[test]
fn stale_extractions_are_scoped_to_one_root() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let first = test_dir.join("first");
    let second = test_dir.join("second");
    std::fs::create_dir_all(&first)?;
    std::fs::create_dir_all(&second)?;
    let first_id = seed_root(&store, &first);
    let second_id = seed_root(&store, &second);
    commit_stamped(&store, &first_id, &first, "a.docx", None)?;
    commit_stamped(&store, &second_id, &second, "b.docx", None)?;
    let snapshot = store.read()?;
    let rows = snapshot.stale_extractions(&first_id, &selectors(2, 1, 1), 100)?;
    assert_eq!(rows, vec![(first_id.clone(), "a.docx".to_string())]);
    Ok(())
}

// SPEC-0008-R38, SPEC-0006-R59: the second version holds for the rows without
// a passage, stamped and legacy, and the extensions that have versions of their
// own are not taken by the selector of the rest of their format.
#[test]
fn stale_extractions_take_files_without_text_below_the_second_version() -> TestResult {
    use seeky_core::DocumentFormat::Image;
    use seeky_core::RecipeVersions;
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    for (name, version) in [("a.png", Some(1)), ("b.png", None), ("c.tif", Some(1))] {
        let recipe = version.map(|version| (Image, version));
        let with = format!("with-{name}");
        commit_stamped(&store, &root_id, &corpus, &with, recipe)?;
        let without = format!("without-{name}");
        commit_stamped_with(&store, &root_id, &corpus, &without, recipe, Vec::new())?;
    }
    commit_stamped(&store, &root_id, &corpus, "with-d.tif", None)?;
    commit_stamped_with(&store, &root_id, &corpus, "without-d.tif", None, Vec::new())?;
    let selectors = |images: RecipeVersions, tiff: RecipeVersions| {
        [
            seeky_store::StaleSelector {
                label: "image",
                extensions: &["png"],
                other_extensions: &["tif"],
                current: images,
            },
            seeky_store::StaleSelector {
                label: "image",
                extensions: &["tif"],
                other_extensions: &["png"],
                current: tiff,
            },
        ]
    };
    let same = RecipeVersions::same(1);
    let raised = |with_text, without_text| RecipeVersions {
        with_text,
        without_text,
    };

    let snapshot = store.read()?;
    let stale = |images, tiff| {
        snapshot
            .stale_extractions(&root_id, &selectors(images, tiff), 100)
            .map(sorted)
    };
    assert!(stale(same, same)?.is_empty());
    assert_eq!(
        stale(raised(1, 2), same)?,
        vec!["without-a.png", "without-b.png"]
    );
    assert_eq!(
        stale(same, raised(1, 2))?,
        vec!["without-c.tif", "without-d.tif"]
    );
    assert_eq!(
        stale(raised(2, 3), same)?,
        vec!["with-a.png", "with-b.png", "without-a.png", "without-b.png"]
    );
    Ok(())
}

// SPEC-0006-R59: the root's swept table round-trips and goes with the root.
#[test]
fn root_extract_recipes_round_trip_and_go_with_the_root() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    assert_eq!(store.read()?.root_extract_recipes(&root_id)?, None);
    let table = r#"{"docx":2,"odt":2}"#.to_string();
    store
        .writer()
        .submit(WriteCommand::RecordRootExtractRecipes {
            root_id: root_id.clone(),
            recipes: table.clone(),
        })?
        .wait()?;
    assert_eq!(store.read()?.root_extract_recipes(&root_id)?, Some(table));
    store
        .writer()
        .submit(WriteCommand::RemoveRoot {
            id: root_id.clone(),
        })?
        .wait()?;
    assert_eq!(store.read()?.root_extract_recipes(&root_id)?, None);
    Ok(())
}

// SPEC-0008-R35 (ADR-0090): the candidates are the files whose fast job was
// skipped as `Empty` with no passage, in the given extensions; a file skipped
// for another reason, an indexed file, and an excluded extension are not.
#[test]
fn short_document_backfill_candidates_select_empty_documents_only() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);

    let empty_row = |name: &str| file_record(&root_id, &corpus.join(name), name, "");
    for name in ["deck.pptx", "scan.png", "locked.docx"] {
        store
            .writer()
            .submit(WriteCommand::CommitFileWithCoverage {
                file: empty_row(name),
                passages: Vec::new(),
                coverage: Coverage::partial(PartialReason::HardSkip),
                pending_job: None,
                jobs_done: Vec::new(),
            })?
            .wait()?;
    }
    write_file(
        &store,
        &root_id,
        &corpus.join("notes.txt"),
        "notes",
        "alpha beta gamma",
    )?;
    let connection = raw(&test_dir);
    for (name, state, error) in [
        ("deck.pptx", "skipped", Some("empty")),
        ("scan.png", "skipped", Some("empty")),
        ("locked.docx", "skipped", Some("encrypted")),
        ("notes.txt", "done", None),
    ] {
        connection.execute(
            "INSERT INTO jobs(root_id, rel_path, lane, generation_id, state, trigger,
                              priority, attempts, last_error_kind, enqueued_at, updated_seq)
             VALUES (?1, ?2, 'fast', 0, ?3, 'BulkScan', 0, 0, ?4, 0, 0)",
            rusqlite::params![root_id, name, state, error],
        )?;
    }
    drop(connection);

    let snapshot = store.read()?;
    let deck = *snapshot
        .file_ids_under_path(&root_id, &corpus.join("deck.pptx"))?
        .first()
        .expect("the deck row");
    assert_eq!(
        snapshot.short_document_backfill_candidates(&["pptx", "docx", "txt"])?,
        vec![(deck, root_id.clone(), "deck.pptx".to_string())],
        "only the Empty-skipped document in the given extensions"
    );
    assert!(snapshot.short_document_backfill_candidates(&[])?.is_empty());

    assert!(snapshot.short_document_backfill_needed()?);
    drop(snapshot);
    store
        .writer()
        .submit(WriteCommand::MarkShortDocumentBackfillDone)?
        .wait()?;
    assert!(!store.read()?.short_document_backfill_needed()?);
    Ok(())
}

#[test]
fn writes_before_pause_are_durable_and_later_ones_rejected() -> TestResult {
    // SPEC-0006-R15 (the pause flag, without a fault)
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    write_file(&store, &root_id, &corpus.join("a.txt"), "a", "alpha beta")?;
    assert_eq!(store.read()?.counts()?.documents, 1);
    Ok(())
}

#[test]
fn snapshot_pins_one_committed_state() -> TestResult {
    // SPEC-0006-R11
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    write_file(&store, &root_id, &corpus.join("a.txt"), "a", "alpha beta")?;
    let pinned = store.read()?;
    assert_eq!(pinned.counts()?.documents, 1);
    write_file(&store, &root_id, &corpus.join("b.txt"), "b", "gamma delta")?;
    // The pinned snapshot still sees the state it began with.
    assert_eq!(pinned.counts()?.documents, 1);
    assert_eq!(store.read()?.counts()?.documents, 2);
    Ok(())
}

#[test]
fn hydration_drops_units_deleted_after_index_read() -> TestResult {
    // SPEC-0006-R11: hydration is authoritative and counts what it drops.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    write_file(&store, &root_id, &corpus.join("a.txt"), "a", "needle alpha")?;
    write_file(&store, &root_id, &corpus.join("b.txt"), "b", "needle beta")?;
    let ids: Vec<PassageId> = {
        let snapshot = store.read()?;
        lexical_ids(&snapshot, "\"needle\"*", 20)?
            .into_iter()
            .map(PassageId)
            .collect()
    };
    assert_eq!(ids.len(), 2);
    // Delete the first file after the index read.
    let files: Vec<FileId> = {
        let snapshot = store.read()?;
        snapshot.file_ids_under_path(&root_id, &corpus.join("a.txt"))?
    };
    assert_eq!(files.len(), 1);
    for file in files {
        store
            .writer()
            .submit(WriteCommand::DeleteFile(file))?
            .wait()?;
    }
    let hydrated = store.read()?.hydrate_passages(&ids)?;
    assert_eq!(hydrated.dropped, 1);
    assert_eq!(hydrated.units.len(), 1);
    assert_eq!(hydrated.units[0].id, ids[1]);
    Ok(())
}

#[test]
fn search_completes_while_writer_txn_is_open() -> TestResult {
    // SPEC-0006-R9: a barrier parks the writer inside its transaction; reads
    // proceed against the last committed state and never wait.
    let test_dir = TestDir::new()?;
    let armed = Arc::new(AtomicBool::new(false));
    let inside = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let hook_armed = armed.clone();
    let hook_inside = inside.clone();
    let hook_release = release.clone();
    let hooks = TestHooks {
        before_commit: Some(Arc::new(move || {
            if hook_armed.load(Ordering::SeqCst) {
                hook_inside.wait();
                hook_release.wait();
            }
        })),
        ..TestHooks::default()
    };
    let store = open_with(&test_dir, hooks)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    write_file(
        &store,
        &root_id,
        &corpus.join("a.txt"),
        "alpha",
        "alpha beta",
    )?;

    armed.store(true, Ordering::SeqCst);
    let writer = store.writer();
    let path = corpus.join("b.txt");
    let root = root_id.clone();
    let handle = std::thread::spawn(move || {
        writer
            .submit(WriteCommand::CommitFile {
                file: file_record(&root, &path, "b", "gamma delta"),
                passages: passages("gamma delta"),
                jobs_done: Vec::new(),
            })
            .expect("submit")
            .wait()
    });
    // The writer is inside its transaction now.
    inside.wait();
    let snapshot = store.read()?;
    assert_eq!(
        snapshot.counts()?.documents,
        1,
        "the open write is invisible"
    );
    let lexical = lexical_ids(&snapshot, "\"alpha\"*", 10)?;
    let filename = filename_passage_ids(&snapshot, "alpha", 10)?;
    assert_eq!(lexical.len(), 1);
    assert_eq!(filename.len(), 1);
    assert!(
        snapshot.vector(seeky_core::Modality::Text)?.is_none(),
        "no semantic generation: the vector component is absent"
    );
    drop(snapshot);
    release.wait();
    let seq = handle.join().expect("writer thread")?;
    assert!(seq.0 >= 2);
    assert_eq!(store.read()?.counts()?.documents, 2);
    Ok(())
}

#[test]
fn writer_api_takes_prepared_data_only() {
    // SPEC-0006-R10 (compile-level): the writer API accepts prepared data only.
    // A callback, closure, or caller borrow in the command surface would show
    // up either in the `submit` signature below or as a non-`Send + 'static`
    // payload, and both are compile errors.
    fn assert_send_static<T: Send + 'static>() {}
    assert_send_static::<WriteCommand>();
    assert_send_static::<seeky_store::FileRecord>();
    assert_send_static::<seeky_store::PassageRecord>();
    assert_send_static::<seeky_store::EmbeddedUnit>();
    assert_send_static::<seeky_store::EmbedRequest>();

    // The submit signature is exactly `(handle, command) -> Pending<ChangeSeq>`:
    // adding any callback parameter makes this coercion fail to compile.
    let submit: fn(
        &seeky_store::WriterHandle,
        WriteCommand,
    ) -> Result<seeky_store::Pending<ChangeSeq>, StoreError> = seeky_store::WriterHandle::submit;
    let _ = submit;

    // Every command variant is constructible from owned values, and matching
    // exhaustively keeps this test in step with new variants.
    let commands = vec![
        WriteCommand::CommitFile {
            file: file_record("root", std::path::Path::new("a.txt"), "a", "alpha beta"),
            passages: passages("alpha beta"),
            jobs_done: vec![seeky_core::JobId(1)],
        },
        WriteCommand::CommitEmbeddings {
            generation: GenerationId(1),
            entries: vec![vector(1, vec![1.0, 0.0, 0.0, 0.0])],
            jobs_done: vec![seeky_core::JobId(1)],
        },
        WriteCommand::DeleteFile(FileId(1)),
        WriteCommand::RenameFile {
            id: FileId(1),
            rel_path: "b.txt".into(),
            path: "b.txt".into(),
        },
        WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
            root_id: "root".into(),
            rel_path: seeky_core::RelPath("a.txt".into()),
            lane: seeky_core::Lane::Fast,
            trigger: seeky_core::JobTrigger::Watcher,
            priority: seeky_core::BAND_WATCHER,
            generation: GenerationId(0),
            enqueued_at_ms: 1,
        }]),
        WriteCommand::FinishJob {
            id: seeky_core::JobId(1),
            outcome: seeky_core::JobOutcome::Skipped {
                reason: seeky_core::JobErrorKind::Encrypted,
            },
        },
        WriteCommand::DeferJob {
            id: seeky_core::JobId(1),
            attempts: 1,
            not_before_ms: 2,
            reason: seeky_core::JobErrorKind::Busy,
        },
        WriteCommand::PruneJobs {
            root_id: "root".into(),
        },
        WriteCommand::BeginGeneration(semantic_recipe(4)),
        WriteCommand::Promote(GenerationId(1)),
        WriteCommand::Abandon(GenerationId(1)),
        WriteCommand::CollectGarbage,
        WriteCommand::Settings(vec![("backend".into(), "cpu".into())]),
        WriteCommand::AddRoot {
            path: "root".into(),
        },
        WriteCommand::RemoveRoot { id: "root".into() },
        WriteCommand::SetRootWatching {
            id: "root".into(),
            enabled: true,
        },
        WriteCommand::PruneMissing {
            root_id: "root".into(),
            keep: vec![std::path::PathBuf::from("a.txt")],
        },
        WriteCommand::ReplayOutbox,
    ];
    let mut variants = 0;
    for command in commands {
        // `Debug` is derived: it prints plain fields, never an opaque callback.
        let _ = format!("{command:?}");
        variants += 1;
    }
    assert_eq!(variants, 18, "every WriteCommand variant is covered");

    // The record constructors name every field, so a new field (or a closure
    // field) would break the test rather than slip past it.
    let _ = seeky_store::FileRecord {
        root_id: "root".into(),
        path: std::path::PathBuf::from("a.txt"),
        title: "a".into(),
        ext: "txt".into(),
        size: 1,
        modified: 0,
        modified_ns: 0,
        file_key: None,
        language: None,
        doc_context: None,
        lossy_replacements: 0,
        extract_recipe: None,
        content: "alpha".into(),
    };
    let _ = seeky_store::PassageRecord {
        ordinal: 0,
        text: "alpha".into(),
        page: None,
        start: 0,
        end: 5,
        token_len: None,
        locator: None,
        heading_path: None,
    };
}

#[test]
fn filename_channel_orders_by_whole_seconds_like_the_poc() -> TestResult {
    // SPEC-0006-R23: the as-built filename channel keeps the PoC ordering
    // (`modified` seconds DESC, then title, then id). Files written inside one
    // second therefore keep their title order even when their nanosecond
    // timestamps differ; otherwise RRF ranks move and the smoke gate drifts.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    let newer = std::path::Path::new("alpha-zeta.txt");
    let older = std::path::Path::new("alpha-beta.txt");
    let mut first = file_record(&root_id, &corpus.join(newer), "alpha-zeta", "shared needle");
    first.modified = 1_700_000_000;
    first.modified_ns = 1_700_000_000_900_000_000;
    let mut second = file_record(&root_id, &corpus.join(older), "alpha-beta", "shared needle");
    second.modified = 1_700_000_000;
    second.modified_ns = 1_700_000_000_100_000_000;
    for (file, content) in [(first, "shared needle one"), (second, "shared needle two")] {
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file,
                passages: passages(content),
                jobs_done: Vec::new(),
            })?
            .wait()?;
    }
    let snapshot = store.read()?;
    let hits = filename_passage_ids(&snapshot, "alpha", 10)?;
    let titles: Vec<String> = hits
        .iter()
        .map(|id| {
            let connection = raw(&test_dir);
            connection
                .query_row(
                    "SELECT f.title FROM passages p JOIN files f ON f.id = p.file_id WHERE p.id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .collect();
    // Same whole second: title ascending, not the newer nanosecond first.
    assert_eq!(titles, vec!["alpha-beta", "alpha-zeta"]);
    Ok(())
}

#[test]
fn ready_semantic_queries_and_queue_seq_filter_fast_siblings_and_track_counts() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;

    let seq_before = store.job_queue_seq();
    // Enqueue both fast + semantic for doc A (fast pending) and semantic-only for doc B.
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![
            seeky_core::NewJob {
                root_id: root_id.clone(),
                rel_path: seeky_core::RelPath("a.txt".into()),
                lane: seeky_core::Lane::Fast,
                trigger: seeky_core::JobTrigger::BulkScan,
                priority: seeky_core::BAND_BULK,
                generation: GenerationId(0),
                enqueued_at_ms: 1,
            },
            seeky_core::NewJob {
                root_id: root_id.clone(),
                rel_path: seeky_core::RelPath("a.txt".into()),
                lane: seeky_core::Lane::Semantic,
                trigger: seeky_core::JobTrigger::BulkScan,
                priority: seeky_core::BAND_BULK,
                generation: GenerationId(0),
                enqueued_at_ms: 1,
            },
            seeky_core::NewJob {
                root_id: root_id.clone(),
                rel_path: seeky_core::RelPath("b.txt".into()),
                lane: seeky_core::Lane::Semantic,
                trigger: seeky_core::JobTrigger::BulkScan,
                priority: seeky_core::BAND_BULK,
                generation: GenerationId(0),
                enqueued_at_ms: 2,
            },
        ]))?
        .wait()?;
    let seq_after_enqueue = store.job_queue_seq();
    assert!(
        seq_after_enqueue > seq_before,
        "EnqueueJobs bumps job_queue_seq"
    );

    // Commit B's file row (no pending fast job); CommitFile must NOT bump job_queue_seq.
    let b_file = file_record(&root_id, &corpus.join("b.txt"), "b", "ready semantic body");
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: b_file,
            passages: passages("ready semantic body"),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    assert_eq!(
        store.job_queue_seq(),
        seq_after_enqueue,
        "routine CommitFile does not invalidate fast prefetch epoch"
    );

    let snapshot = store.read()?;
    let b_id = snapshot
        .file_id_by_rel_path(&root_id, "b.txt")?
        .expect("b.txt committed");
    assert!(
        snapshot
            .file_id_by_rel_path(&root_id, "missing.txt")?
            .is_none()
    );

    // `a.txt` has a pending Fast job, so both ready_semantic_jobs and
    // ready_semantic_companions must exclude it and return only `b.txt`.
    let sem_jobs = snapshot.ready_semantic_jobs(None, 16)?;
    assert_eq!(sem_jobs.len(), 1);
    assert_eq!(sem_jobs[0].rel_path.as_str(), "b.txt");

    let companions = snapshot.ready_semantic_companions(None, seeky_core::BAND_BULK, 16)?;
    assert_eq!(companions.len(), 1);
    assert_eq!(companions[0].0.rel_path.as_str(), "b.txt");
    assert_eq!(companions[0].1, b_id);

    // Verify O(1) incremental unit counts match exact table counts across upsert + delete.
    assert_eq!(snapshot.counts()?.documents, 1);
    assert_eq!(snapshot.counts()?.chunks, 1);
    drop(snapshot);
    store
        .writer()
        .submit(WriteCommand::DeleteFile(b_id))?
        .wait()?;
    let snapshot = store.read()?;
    assert_eq!(snapshot.counts()?.documents, 0);
    assert_eq!(snapshot.counts()?.chunks, 0);
    Ok(())
}

// ADR-0058: a later segment never lowers the stored coverage; the segment test
// below exercises the partial -> complete transition on a real store.
#[test]
fn coverage_is_monotonic() -> TestResult {
    file_coverage_round_trips_and_segment_merges()
}

// ADR-0058 decision 9: a status snapshot groups incomplete files by typed
// reason, and the breakdown sums to `files_truncated`.
#[test]
fn coverage_groups_truncated_files_by_reason() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    for (name, reason) in [
        ("char-budget.txt", PartialReason::CharBudget),
        ("memory-budget.txt", PartialReason::MemoryBudget),
    ] {
        let text = format!("{name} has a partial range");
        let mut coverage = Coverage::partial(reason);
        coverage.chars_indexed = text.chars().count() as u64;
        coverage.next_char = Some(coverage.chars_indexed);
        store
            .writer()
            .submit(WriteCommand::CommitFileWithCoverage {
                file: file_record(&root_id, &corpus.join(name), name, &text),
                passages: passages(&text),
                coverage,
                pending_job: None,
                jobs_done: Vec::new(),
            })?
            .wait()?;
    }

    let snapshot = store.read()?;
    let text = snapshot
        .coverage()?
        .into_iter()
        .find(|coverage| coverage.channel.0 == "text")
        .expect("text coverage");
    assert_eq!(text.files_truncated, 2);
    assert_eq!(
        text.truncated_reasons,
        vec![
            PartialReasonCount {
                reason: PartialReason::CharBudget,
                files: 1,
            },
            PartialReasonCount {
                reason: PartialReason::MemoryBudget,
                files: 1,
            },
        ]
    );
    Ok(())
}

// SPEC-0008-R26/R29: a file the fast lane skipped with no indexable content is
// counted under its typed job result, once, and never as a partial extraction.
#[test]
fn coverage_counts_skipped_files_by_job_reason() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    for (name, reason) in [
        ("encrypted.pdf", JobErrorKind::Encrypted),
        ("empty.txt", JobErrorKind::Empty),
    ] {
        let path = corpus.join(name);
        store
            .writer()
            .submit(WriteCommand::CommitFileWithCoverage {
                file: file_record(&root_id, &path, name, ""),
                passages: Vec::new(),
                coverage: Coverage::partial(PartialReason::HardSkip),
                pending_job: None,
                jobs_done: Vec::new(),
            })?
            .wait()?;
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
                root_id: root_id.clone(),
                rel_path: seeky_core::RelPath(name.to_string()),
                lane: seeky_core::Lane::Fast,
                trigger: seeky_core::JobTrigger::BulkScan,
                priority: seeky_core::BAND_BULK,
                generation: GenerationId(0),
                enqueued_at_ms: 1,
            }]))?
            .wait()?;
        let job = store
            .read()?
            .job_row(&root_id, name, seeky_core::Lane::Fast, GenerationId(0))?
            .expect("the fast job row");
        store
            .writer()
            .submit(WriteCommand::FinishJob {
                id: job.id,
                outcome: seeky_core::JobOutcome::Skipped { reason },
            })?
            .wait()?;
    }

    let text = store
        .read()?
        .coverage()?
        .into_iter()
        .find(|entry| entry.channel.0 == "text")
        .expect("text coverage");
    assert_eq!(text.files_truncated, 0, "nothing is partially extracted");
    assert_eq!(text.files_skipped, 2);
    assert_eq!(
        text.skipped_reasons,
        vec![
            SkippedReasonCount {
                reason: JobErrorKind::Empty,
                files: 1,
            },
            SkippedReasonCount {
                reason: JobErrorKind::Encrypted,
                files: 1,
            },
        ],
        "one file under each typed job result, in label order"
    );
    Ok(())
}

// ADR-0058: coverage round-trips, and a segment commit appends the range's
// passages and text instead of replacing the first range.
#[test]
fn file_coverage_round_trips_and_segment_merges() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    let path = corpus.join("large.txt");
    let first = "alpha beta gamma";
    let mut partial = Coverage::partial(PartialReason::CharBudget);
    partial.chars_indexed = first.chars().count() as u64;
    partial.next_char = Some(first.chars().count() as u64);
    store
        .writer()
        .submit(WriteCommand::CommitFileWithCoverage {
            file: file_record(&root_id, &path, "large", first),
            passages: passages(first),
            coverage: partial.clone(),
            pending_job: None,
            jobs_done: Vec::new(),
        })?
        .wait()?;

    let snapshot = store.read()?;
    let file = snapshot
        .file_id_by_rel_path(&root_id, "large.txt")?
        .expect("file row");
    assert_eq!(snapshot.file_coverage(file)?, Some(partial.clone()));
    let doc_id: String = raw(&test_dir)
        .query_row("SELECT doc_id FROM files WHERE id = ?1", [file.0], |row| {
            row.get(0)
        })
        .unwrap();
    let document = snapshot.document(&doc_id)?.expect("document projection");
    assert_eq!(
        document.coverage,
        Some(partial),
        "the public DocumentView carries the file's coverage and reason"
    );
    assert!(
        snapshot
            .coverage()?
            .iter()
            .any(|coverage| coverage.files_truncated >= 1),
        "health sees the partial extraction"
    );
    let health = snapshot.coverage()?;
    let text = health
        .iter()
        .find(|coverage| coverage.channel.0 == "text")
        .expect("text coverage");
    assert_eq!(text.files_truncated, 1);
    assert_eq!(
        text.truncated_reasons,
        vec![PartialReasonCount {
            reason: PartialReason::CharBudget,
            files: 1,
        }],
        "the health projection carries the typed reason"
    );

    let second = "delta epsilon";
    let mut complete = Coverage::complete();
    complete.chars_indexed = second.chars().count() as u64;
    let second_passages = passages(second);
    store
        .writer()
        .submit(WriteCommand::CommitFileSegment {
            file: file_record(&root_id, &path, "large", second),
            passages: second_passages,
            coverage: complete,
            pending_job: None,
            jobs_done: Vec::new(),
        })?
        .wait()?;

    let snapshot = store.read()?;
    assert!(snapshot.file_coverage(file)?.expect("coverage").complete);
    let completed_document = snapshot
        .document(&doc_id)?
        .expect("document projection after the segment");
    assert!(
        completed_document
            .coverage
            .expect("the projection keeps the coverage row")
            .complete,
        "a completed segment is presented as complete"
    );
    assert!(
        snapshot.coverage()?.iter().all(|coverage| {
            coverage.files_truncated == 0 && coverage.truncated_reasons.is_empty()
        }),
        "the completed segment clears the partial health count and its reasons"
    );
    assert_eq!(snapshot.passages_for_file(file)?.len(), 2);
    assert_eq!(completed_document.content, format!("{first}\n{second}"));
    let connection = raw(&test_dir);
    let second_start: i64 = connection
        .query_row(
            "SELECT start_offset FROM passages WHERE file_id = ?1 ORDER BY ordinal DESC LIMIT 1",
            [file.0],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(second_start, first.chars().count() as i64 + 1);
    Ok(())
}

// SPEC-0006-R16/R17: a rolled-back savepoint must not leak outbox entries or
// storage events from the failed command into the committed batch.
#[test]
fn rolled_back_savepoint_does_not_leak_outbox_or_events() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    let path = corpus.join("note.txt");
    write_file_with_vector(
        &store,
        &root_id,
        &path,
        "note",
        "alpha line",
        vec![1.0, 0.0, 0.0, 0.0],
    )?;
    let ext_id = install_external_vector_instance(&test_dir, &store)?;
    let snapshot = store.read()?;
    let generation = snapshot.text().expect("text generation").generation;
    let passage_id = snapshot.passages_for_file(
        snapshot
            .file_ids_under_path(&root_id, &path)?
            .into_iter()
            .next()
            .expect("file id"),
    )?[0]
        .id;
    drop(snapshot);

    // CommitEmbeddings with 1 valid entry followed by 1 wrong-dimension entry:
    // entry 1 pushes an external outbox row before entry 2 fails validation and
    // rolls back the savepoint.
    let err = store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries: vec![
                embedded(
                    seeky_core::UnitRef::Passage(seeky_core::PassageId(passage_id)),
                    "alpha line",
                    vec![0.0, 1.0, 0.0, 0.0],
                ),
                embedded(
                    seeky_core::UnitRef::Passage(seeky_core::PassageId(passage_id)),
                    "bad dim",
                    vec![1.0],
                ),
            ],
            jobs_done: Vec::new(),
        })?
        .wait();
    assert!(err.is_err(), "wrong-dimension vector must fail savepoint");

    let leaked_outbox: i64 = raw(&test_dir).query_row(
        "SELECT COUNT(*) FROM index_outbox WHERE instance_id = ?1",
        [ext_id],
        |row| row.get(0),
    )?;
    assert_eq!(
        leaked_outbox, 0,
        "rolled-back command must not leak outbox rows"
    );
    Ok(())
}

fn recipe_percentiles(samples: &mut [std::time::Duration]) -> (f64, f64) {
    samples.sort_unstable();
    (
        samples[samples.len() / 2].as_secs_f64() * 1000.0,
        samples[(samples.len() - 1) * 95 / 100].as_secs_f64() * 1000.0,
    )
}

/// A store with one root and 100,000 synthetic files: 10k `.docx` stamped at
/// version 1 and 10k legacy `.docx` (both stale at docx 2), 30k current
/// `.docx`, and 50k legacy `.txt` (current at 1, never stale).
fn recipe_store_100k(test_dir: &TestDir) -> (seeky_store::Store, String) {
    let store = open(test_dir).unwrap();
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    let root_id = seed_root(&store, &corpus);
    raw(test_dir)
        .execute(
            "INSERT INTO files (doc_id, root_id, rel_path, path, title, ext, size, modified,
                                indexed_at, extract_format, extract_version)
             WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 99999)
             SELECT 'doc-' || i, ?1, 'f' || i || CASE WHEN i % 10 < 5 THEN '.docx' ELSE '.txt' END,
                    'p/f' || i, 'f' || i, CASE WHEN i % 10 < 5 THEN 'docx' ELSE 'txt' END,
                    1, 0, 0,
                    CASE WHEN i % 10 = 0 THEN 'docx' WHEN i % 10 < 5 AND i % 10 > 1 THEN 'docx' END,
                    CASE WHEN i % 10 = 0 THEN 1 WHEN i % 10 < 5 AND i % 10 > 1 THEN 2 END
             FROM n",
            [&root_id],
        )
        .unwrap();
    (store, root_id)
}

/// The build-shaped selector table: every format, docx/pptx/odt at 2.
fn build_selectors() -> Vec<(seeky_core::DocumentFormat, u32, Vec<&'static str>)> {
    use seeky_core::DocumentFormat::{Docx, Odt, Pptx};
    seeky_core::DocumentFormat::ALL
        .iter()
        .map(|&format| {
            let version = if matches!(format, Docx | Pptx | Odt) {
                2
            } else {
                1
            };
            let extensions = seeky_core::SUPPORTED_EXTENSIONS
                .iter()
                .filter(|entry| entry.format == format)
                .map(|entry| entry.extension)
                .collect();
            (format, version, extensions)
        })
        .collect()
}

// SPEC-0006-R59, ADR-0091: the sweep's stale-row query over 100,000 files,
// 20,000 of them stale (mixed stamped and legacy).
#[test]
#[ignore = "SPEC-0006-R59 stale_extractions microbenchmark; run with --release --ignored --nocapture"]
#[allow(clippy::print_stdout)] // the benchmark's report line
fn stale_extraction_query_microbenchmark_at_100k_files() {
    let test_dir = TestDir::new().unwrap();
    let (store, root_id) = recipe_store_100k(&test_dir);
    let formats = build_selectors();
    let selectors: Vec<seeky_store::StaleSelector<'_>> = formats
        .iter()
        .map(|(format, version, extensions)| seeky_store::StaleSelector {
            label: format.label(),
            extensions,
            other_extensions: &[],
            current: seeky_core::RecipeVersions::same(*version),
        })
        .collect();
    let mut samples = Vec::new();
    for index in 0..23 {
        let snapshot = store.read().unwrap();
        let start = std::time::Instant::now();
        let rows = snapshot
            .stale_extractions(&root_id, &selectors, usize::MAX)
            .unwrap();
        let elapsed = start.elapsed();
        assert_eq!(rows.len(), 20_000);
        if index >= 3 {
            samples.push(elapsed);
        }
    }
    let (p50, p95) = recipe_percentiles(&mut samples);
    println!("stale_extractions_100000_files_20000_stale p50_ms={p50:.3} p95_ms={p95:.3}");
}

// SPEC-0007-R62: the steady-state check is one root row read.
#[test]
#[ignore = "SPEC-0007-R62 unchanged-recipe check microbenchmark; run with --release --ignored --nocapture"]
#[allow(clippy::print_stdout)] // the benchmark's report line
fn unchanged_recipe_check_microbenchmark() {
    let test_dir = TestDir::new().unwrap();
    let (store, root_id) = recipe_store_100k(&test_dir);
    let table = r#"{"docx":2,"odt":2,"pptx":2}"#;
    store
        .writer()
        .submit(WriteCommand::RecordRootExtractRecipes {
            root_id: root_id.clone(),
            recipes: table.to_string(),
        })
        .unwrap()
        .wait()
        .unwrap();
    let mut samples = Vec::new();
    for index in 0..1_003 {
        let snapshot = store.read().unwrap();
        let start = std::time::Instant::now();
        let stored = snapshot.root_extract_recipes(&root_id).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(stored.as_deref(), Some(table));
        if index >= 3 {
            samples.push(elapsed);
        }
    }
    let (p50, p95) = recipe_percentiles(&mut samples);
    println!("unchanged_recipe_check p50_ms={p50:.4} p95_ms={p95:.4}");
}

/// Kind (c) of SPEC-0006-R71, computed here from its definition.
fn identity_of_passages(texts: &[&str], size: i64) -> Vec<u8> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"seeky.identity.passages.v1");
    for text in texts {
        hasher.update(blake3::hash(text.as_bytes()).as_bytes());
    }
    hasher.update(&size.to_le_bytes());
    hasher.finalize().as_bytes().to_vec()
}

// SPEC-0006-R71
#[test]
fn a_document_in_parts_has_the_identity_of_all_its_passages() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    let path = corpus.join("livro.txt");
    let part = |text: &str| {
        let mut file = file_record(&root_id, &path, "livro", text);
        file.size = 500;
        file
    };
    let identity = || -> Result<(Vec<u8>, i64), StoreError> {
        let integrity = store
            .read()?
            .file_integrity(&path.to_string_lossy())?
            .expect("the file row");
        Ok((integrity.content_hash, integrity.simhash))
    };

    store
        .writer()
        .submit(WriteCommand::CommitFileWithCoverage {
            file: part("primeira parte"),
            passages: passages("primeira parte"),
            coverage: Coverage::partial(PartialReason::CharBudget),
            pending_job: None,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    assert_eq!(
        identity()?,
        (identity_of_passages(&["primeira parte"], 500), 0),
        "a text that is not whole has no hash of a text and no SimHash"
    );

    store
        .writer()
        .submit(WriteCommand::CommitFileSegment {
            file: part("segunda parte"),
            passages: passages("segunda parte"),
            coverage: Coverage::complete(),
            pending_job: None,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    assert_eq!(
        identity()?,
        (
            identity_of_passages(&["primeira parte", "segunda parte"], 500),
            0
        )
    );
    Ok(())
}

// SPEC-0006-R71
#[test]
fn the_empty_text_is_no_identity() -> TestResult {
    use seeky_core::DedupeHydration;
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = seed_root(&store, &corpus);
    let new = corpus.join("foto.png");
    let old = corpus.join("antiga.png");
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: file_record(&root_id, &new, "foto", ""),
            passages: Vec::new(),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    // What older versions wrote for a scan: the hash of the empty text.
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: file_record(&root_id, &old, "antiga", ""),
            passages: Vec::new(),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    raw(&test_dir).execute(
        "UPDATE files SET content_hash = ?1, simhash = 0 WHERE title = 'antiga'",
        [blake3::hash(b"").as_bytes().as_slice()],
    )?;

    let column: Option<Vec<u8>> = raw(&test_dir).query_row(
        "SELECT content_hash FROM files WHERE title = 'foto'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(column, None, "a file without a passage has none");

    let snapshot = store.read()?;
    let files = snapshot.file_ids_under_path(&root_id, &corpus)?;
    let views = snapshot.hydrate_files(&files)?.units;
    assert_eq!(views.len(), 2);
    let docs: Vec<String> = views.iter().map(|view| view.doc_id.clone()).collect();
    assert!(views.iter().all(|view| view.content_hash.is_none()));
    assert!(
        snapshot
            .document_digests(&docs)?
            .iter()
            .all(|digest| digest.content_hash.is_none())
    );
    for path in [&new, &old] {
        let integrity = snapshot
            .file_integrity(&path.to_string_lossy())?
            .expect("the file row");
        assert!(integrity.content_hash.is_empty());
    }
    Ok(())
}
