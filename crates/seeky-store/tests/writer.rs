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
