//! Data files are found by their words, not by meaning (ADR-0116,
//! SPEC-0008-R39, SPEC-0006-R81): the lanes make no vector for them, and an
//! index of an older version loses those that it has.
//!
//! Hardware-free: a recording `TextEmbedder` stands in for inference, and the
//! corpus is synthetic.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, TestResult, config, wait_until};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, JobState, Lane, Modality,
    ModelRole, PassageId, Precision, ProviderKind, TaggedVector, TextEmbedder, UnitRef,
};
use seeky_engine::{Engine, SearchRequest};
use seeky_store::{
    DATA_VECTOR_BATCH, EmbeddedUnit, Store, StoreConfig, VolumeDiskSpace, WriteCommand,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const DIMENSION: u32 = 8;
const PARITY: &str = "pg-fake-data";
/// In every data file of the fixtures, and in no other file.
const MARK: &str = "quokka";

/// Keeps every passage that reaches inference.
struct Recording {
    descriptor: ActiveModelDescriptor,
    passages: Mutex<Vec<String>>,
}

impl Recording {
    fn new(space: &str) -> Arc<Self> {
        Arc::new(Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: format!("fake-data-{space}"),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(DIMENSION),
                space_id: Some(space.into()),
                parity_group: Some(PARITY.into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            passages: Mutex::new(Vec::new()),
        })
    }

    fn passages(&self) -> Vec<String> {
        self.passages.lock().unwrap().clone()
    }

    fn vector(&self, text: &str) -> TaggedVector {
        let mut values = vec![1.0_f32; DIMENSION as usize];
        for (index, byte) in text.bytes().enumerate() {
            values[index % DIMENSION as usize] += f32::from(byte % 16);
        }
        TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap(),
            parity_group: Some(PARITY.into()),
            modality: Modality::Text,
            values,
        }
    }
}

impl TextEmbedder for Recording {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        DIMENSION
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(self.vector(text))
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.passages
            .lock()
            .unwrap()
            .extend(passages.iter().map(ToString::to_string));
        Ok(passages.iter().map(|text| self.vector(text)).collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

const DATA: [&str; 2] = ["report.json", "export.csv"];
const TEXT: [&str; 2] = ["notes.txt", "plan.md"];
/// Rows of an export that is cut into more passages than one transaction
/// removes vectors of.
const LARGE: usize = 60_000;

/// Two data files and two text files; `rows` more lines make the export large.
fn corpus(test_dir: &TestDir, rows: usize) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join(DATA[0]),
        format!(r#"{{"animal": "{MARK}", "city": "Lisboa"}}"#),
    )?;
    let mut export = format!("name,count\n{MARK},3\notter,5\n");
    for row in 0..rows {
        export.push_str(&format!("item number {row} of the export,{}\n", row % 97));
    }
    std::fs::write(corpus.join(DATA[1]), export)?;
    std::fs::write(
        corpus.join(TEXT[0]),
        "Notes about the renewal of the annual contract.",
    )?;
    std::fs::write(
        corpus.join(TEXT[1]),
        "# Plan\n\nThe budget covers local search.",
    )?;
    Ok(corpus)
}

fn open(test_dir: &TestDir, embedder: &Arc<Recording>) -> seeky_engine::Result<Engine> {
    Engine::open_with_embedder_for_test(config(test_dir), Arc::new(NoopEvents), embedder.clone())
}

fn open_store(test_dir: &TestDir) -> Result<Store, Box<dyn std::error::Error>> {
    let dir = test_dir.join("data");
    Ok(Store::open(
        StoreConfig::new(dir.clone()),
        Arc::new(VolumeDiskSpace::new(dir)),
    )?)
}

fn lanes_idle(engine: &Engine) -> bool {
    let status = engine.index_control().status();
    status
        .lanes
        .iter()
        .all(|lane| lane.pending == 0 && lane.in_flight == 0)
}

fn complete(engine: &Engine, files: u64) -> bool {
    engine
        .index_control()
        .status()
        .coverage
        .iter()
        .any(|coverage| coverage.active && coverage.files_complete == files)
}

fn vectors(engine: &Engine) -> i64 {
    engine.status().unwrap().counts.embeddings
}

/// Index the fixtures and wait until every file is complete.
fn index(
    engine: &Engine,
    test_dir: &TestDir,
    rows: usize,
) -> Result<String, Box<dyn std::error::Error>> {
    engine.index_path(&corpus(test_dir, rows)?)?;
    assert!(
        wait_until(|| complete(engine, 4) && lanes_idle(engine)),
        "{:?}",
        engine.index_control().status()
    );
    Ok(engine.status()?.roots[0].id.clone())
}

/// What an older version left: a vector for every passage of the data files.
/// Returns how many.
fn make_old(test_dir: &TestDir, root: &str) -> Result<i64, Box<dyn std::error::Error>> {
    let embedder = Recording::new("fake/data");
    let store = open_store(test_dir)?;
    let generation = store.read()?.text().expect("a generation").generation;
    let mut added = 0;
    for name in DATA {
        let passages = {
            let snapshot = store.read()?;
            let file = snapshot.file_id_by_rel_path(root, name)?.expect("indexed");
            snapshot.passages_for_file(file)?
        };
        added += i64::try_from(passages.len())?;
        let entries = passages
            .iter()
            .map(|passage| {
                let input = format!("old input {}", passage.id);
                EmbeddedUnit {
                    unit: UnitRef::Passage(PassageId(passage.id)),
                    parity_group: PARITY.into(),
                    values: embedder.vector(&input).values,
                    input,
                }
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
    }
    store.shutdown()?;
    Ok(added)
}

/// A semantic job of a data file that waits, as an older version left it.
fn leave_a_job(test_dir: &TestDir, root: &str) -> TestResult {
    let store = open_store(test_dir)?;
    let generation = store.read()?.text().expect("a generation").generation;
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
            root_id: root.to_string(),
            rel_path: seeky_core::RelPath(DATA[0].into()),
            lane: Lane::Semantic,
            trigger: seeky_core::JobTrigger::BulkScan,
            priority: seeky_core::BAND_BULK,
            generation,
            enqueued_at_ms: seeky_engine::indexing::now_ms(),
        }]))?
        .wait()?;
    store.shutdown()?;
    Ok(())
}

/// The state of the semantic job of a file in the active generation.
fn semantic_job(
    test_dir: &TestDir,
    root: &str,
    name: &str,
) -> Result<Option<JobState>, Box<dyn std::error::Error>> {
    let store = open_store(test_dir)?;
    let snapshot = store.read()?;
    let generation = snapshot.text().expect("a generation").generation;
    let job = snapshot.job_row(root, name, Lane::Semantic, generation)?;
    drop(snapshot);
    store.shutdown()?;
    Ok(job.map(|job| job.state))
}

fn search(engine: &Engine, query: &str) -> seeky_engine::Result<seeky_core::SearchResponse> {
    engine.search(&SearchRequest {
        query: query.into(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    })
}

fn found(response: &seeky_core::SearchResponse, name: &str) -> bool {
    response.hits.iter().any(|hit| hit.path.ends_with(name))
}

// SPEC-0008-R39, SPEC-0007-R17
#[test]
fn a_data_file_gets_no_vectors() -> TestResult {
    let test_dir = TestDir::new("data-no-vectors")?;
    let embedder = Recording::new("fake/data");
    let engine = open(&test_dir, &embedder)?;

    let root = index(&engine, &test_dir, 0)?;

    let passages = embedder.passages();
    assert!(
        passages.iter().all(|passage| !passage.contains(MARK)),
        "{passages:?}"
    );
    assert_eq!(passages.len(), 2, "one passage of each text file");
    assert_eq!(vectors(&engine), 2);
    assert_eq!(engine.status()?.counts.chunks, 4, "all four are cut");
    engine.shutdown()?;
    for name in DATA {
        assert_eq!(semantic_job(&test_dir, &root, name)?, None, "{name}");
    }
    assert_eq!(
        semantic_job(&test_dir, &root, TEXT[0])?,
        Some(JobState::Done)
    );
    Ok(())
}

// SPEC-0006-R81
#[test]
fn an_old_index_loses_the_vectors_of_data_files_and_embeds_nothing() -> TestResult {
    let test_dir = TestDir::new("data-old-index")?;
    let embedder = Recording::new("fake/data");
    let engine = open(&test_dir, &embedder)?;
    let root = index(&engine, &test_dir, 0)?;
    engine.shutdown()?;
    assert_eq!(make_old(&test_dir, &root)?, 2);

    let embedder = Recording::new("fake/data");
    let engine = open(&test_dir, &embedder)?;

    assert!(
        wait_until(|| vectors(&engine) == 2 && lanes_idle(&engine)),
        "{} vectors, {:?}",
        vectors(&engine),
        engine.index_control().status()
    );
    assert!(complete(&engine, 4));
    assert_eq!(embedder.passages(), Vec::<String>::new());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R17: the data file has no vector here, so only its extension keeps
// the job from the model.
#[test]
fn a_job_that_an_older_version_left_ends_without_a_call_of_the_model() -> TestResult {
    let test_dir = TestDir::new("data-old-job")?;
    let embedder = Recording::new("fake/data");
    let engine = open(&test_dir, &embedder)?;
    let root = index(&engine, &test_dir, 0)?;
    engine.shutdown()?;
    leave_a_job(&test_dir, &root)?;

    let embedder = Recording::new("fake/data");
    let engine = open(&test_dir, &embedder)?;

    assert!(
        wait_until(|| lanes_idle(&engine)),
        "{:?}",
        engine.index_control().status()
    );
    assert_eq!(embedder.passages(), Vec::<String>::new());
    assert_eq!(vectors(&engine), 2);
    engine.shutdown()?;
    assert_eq!(
        semantic_job(&test_dir, &root, DATA[0])?,
        Some(JobState::Done)
    );
    Ok(())
}

// SPEC-0006-R81: a close keeps the transactions that ended, and nothing says
// that the work is done until it is.
#[test]
fn a_stop_in_the_middle_goes_on_at_the_next_start() -> TestResult {
    let test_dir = TestDir::new("data-stop")?;
    let embedder = Recording::new("fake/data");
    let engine = open(&test_dir, &embedder)?;
    let root = index(&engine, &test_dir, LARGE)?;
    engine.shutdown()?;
    let old = make_old(&test_dir, &root)?;
    assert!(old > i64::try_from(DATA_VECTOR_BATCH)?, "{old} vectors");
    // The state that a close after the first transaction leaves.
    let store = open_store(&test_dir)?;
    assert!(store.remove_data_vectors(DATA_VECTOR_BATCH)?);
    let left = store.read()?.counts()?.embeddings;
    assert_eq!(left, 2 + old - i64::try_from(DATA_VECTOR_BATCH)?);
    store.shutdown()?;

    // A close during the work ends it without an error.
    open(&test_dir, &embedder)?.shutdown()?;
    let engine = open(&test_dir, &embedder)?;

    assert!(
        wait_until(|| vectors(&engine) == 2),
        "{} vectors",
        vectors(&engine)
    );
    engine.shutdown()?;
    let store = open_store(&test_dir)?;
    assert!(!store.data_vectors_left()?);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R81: a search reads the last commit and never waits for this work.
#[test]
fn a_search_answers_while_these_vectors_leave() -> TestResult {
    let test_dir = TestDir::new("data-search-during")?;
    let embedder = Recording::new("fake/data");
    let engine = open(&test_dir, &embedder)?;
    let root = index(&engine, &test_dir, LARGE)?;
    engine.shutdown()?;
    let old = make_old(&test_dir, &root)?;
    assert!(old > i64::try_from(DATA_VECTOR_BATCH)?, "{old} vectors");

    let engine = open(&test_dir, &embedder)?;
    let mut searches = 0;
    let mut during = 0;
    let finished = wait_until(|| {
        let left = vectors(&engine) - 2;
        let response = search(&engine, MARK).expect("a search answers");
        assert!(response.semantic_used, "{response:?}");
        for name in DATA {
            assert!(found(&response, name), "{name} with {left} left");
        }
        searches += 1;
        during += usize::from(left > 0);
        vectors(&engine) == 2
    });

    assert!(
        finished,
        "{} vectors after {searches} searches",
        vectors(&engine)
    );
    assert!(during > 0, "no search ran while the vectors left");
    engine.shutdown()?;
    Ok(())
}

// SPEC-0008-R39
#[test]
fn a_data_file_is_found_by_its_words_while_meaning_is_on() -> TestResult {
    let test_dir = TestDir::new("data-found-by-words")?;
    let embedder = Recording::new("fake/data");
    let engine = open(&test_dir, &embedder)?;
    index(&engine, &test_dir, 0)?;

    let response = search(&engine, MARK)?;

    assert!(response.semantic_used, "{response:?}");
    for name in DATA {
        assert!(found(&response, name), "{name}: {response:?}");
    }
    engine.shutdown()?;
    Ok(())
}

// SPEC-0006-R81
#[test]
fn a_new_model_is_promoted_without_data_files() -> TestResult {
    let test_dir = TestDir::new("data-new-model")?;
    let first = Recording::new("fake/data");
    let engine = open(&test_dir, &first)?;
    index(&engine, &test_dir, 0)?;

    let second = Recording::new("fake/data-next");
    engine.install_embedder_for_test(second.clone())?;

    assert!(
        wait_until(|| {
            let status = engine.generation_status_for_test().unwrap();
            status.iter().all(|status| status.building.is_none()) && lanes_idle(&engine)
        }),
        "{:?}",
        engine.generation_status_for_test()?
    );
    assert!(complete(&engine, 4));
    let passages = second.passages();
    assert_eq!(passages.len(), 2, "{passages:?}");
    assert!(passages.iter().all(|passage| !passage.contains(MARK)));
    assert!(search(&engine, "contract")?.semantic_used);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R17: the reconcile pairs a rename by the identity of the file, also
// across extensions. A data file that became a text file then needs the vectors
// that it never had. The reconcile runs here while the engine is open, so the
// backfill of an open does not do it instead. The Windows walk reads no identity
// and takes the file as new; the unit test of the reconcile covers the pairing.
#[test]
fn a_data_file_renamed_to_text_gets_vectors() -> TestResult {
    let test_dir = TestDir::new("data-renamed")?;
    let embedder = Recording::new("fake/data");
    let engine = open(&test_dir, &embedder)?;
    let root = index(&engine, &test_dir, 0)?;
    // No watcher sees the rename; watching again reconciles the folder.
    engine.set_root_watching(&root, false)?;
    let corpus = test_dir.join("corpus");
    std::fs::rename(corpus.join(DATA[0]), corpus.join("report.txt"))?;

    engine.set_root_watching(&root, true)?;

    assert!(
        wait_until(|| vectors(&engine) == 3 && lanes_idle(&engine)),
        "{} vectors, {:?}",
        vectors(&engine),
        engine.index_control().status()
    );
    assert!(
        embedder
            .passages()
            .iter()
            .any(|passage| passage.contains(MARK))
    );
    engine.shutdown()?;
    Ok(())
}
