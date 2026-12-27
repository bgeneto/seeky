//! An index that does not answer takes only its own answers away
//! (ADR-0106 decision 3, SPEC-0010-R77, SPEC-0002-R74).
//!
//! Each test damages one real index of a real store, as a person's disk could:
//! files that are gone, a table that is lost, or an instance that is not ready.

#![allow(clippy::unwrap_used)]

mod common;

use common::{NoopEvents, TestDir, TestResult, config, lexical_engine};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, CrossEncoderReranker, DegradeReason, Emission,
    GovernorHint, GovernorMode, InferError, MissingMeaning, Modality, ModelRole, Precision,
    ProviderKind, RankingConfig, RankingEvent, RerankOptions, TaggedVector, TextEmbedder,
};
use seeky_engine::{
    Engine, SearchHit, SearchMode, SearchOptions, SearchPoll, SearchRequest, SearchSessionOptions,
    SearchUpdate, SessionOutcome,
};
use seeky_store::{Store, StoreConfig, TestHooks, VolumeDiskSpace, WriteCommand};
use std::collections::BTreeSet;
use std::error::Error;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Gives the same vector to the same text, without a model.
struct FakeEmbedder {
    descriptor: ActiveModelDescriptor,
    fails_queries: bool,
}

impl FakeEmbedder {
    fn new() -> Arc<Self> {
        Self::with("fake-space", false)
    }

    /// Of the vector space `space`; `fails_queries` makes no query vector.
    fn with(space: &str, fails_queries: bool) -> Arc<Self> {
        Arc::new(Self {
            fails_queries,
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-missing-index".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(4),
                space_id: Some(space.into()),
                parity_group: Some("pg-fake".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
        })
    }

    fn vector(&self, text: &str) -> TaggedVector {
        let mut values = vec![0.1_f32; 4];
        for (index, byte) in text.bytes().enumerate() {
            values[index % 4] += f32::from(byte);
        }
        TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: self.descriptor.parity_group.clone(),
            modality: Modality::Text,
            values,
        }
    }
}

impl TextEmbedder for FakeEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        4
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        if self.fails_queries {
            return Err(InferError::Cancelled);
        }
        Ok(self.vector(text))
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        Ok(passages.iter().map(|text| self.vector(text)).collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

/// One file that `notice` finds by its text and its name, one by its name
/// alone, and one by neither.
const CORPUS: [(&str, &str); 3] = [
    (
        "atlas-notice.txt",
        "The written notice period of the atlas contract is thirty days.",
    ),
    (
        "notice.md",
        "Roses and tulips grow in the garden behind the house.",
    ),
    (
        "budget.txt",
        "The annual budget of the project was approved in March.",
    ),
];

fn with_model(test_dir: &TestDir) -> Result<Engine, Box<dyn Error>> {
    with_embedder(test_dir, FakeEmbedder::new())
}

fn with_embedder(
    test_dir: &TestDir,
    embedder: Arc<FakeEmbedder>,
) -> Result<Engine, Box<dyn Error>> {
    Ok(Engine::open_with_embedder_for_test(
        config(test_dir),
        Arc::new(NoopEvents),
        embedder,
    )?)
}

fn indexed(name: &str) -> Result<(TestDir, Engine), Box<dyn Error>> {
    indexed_with(name, FakeEmbedder::new())
}

fn indexed_with(
    name: &str,
    embedder: Arc<FakeEmbedder>,
) -> Result<(TestDir, Engine), Box<dyn Error>> {
    let test_dir = TestDir::new(name)?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    for (file, text) in CORPUS {
        std::fs::write(root.join(file), text)?;
    }
    let engine = with_embedder(&test_dir, embedder)?;
    engine.index_path(&root)?;
    Ok((test_dir, engine))
}

/// Changes the database of a closed engine as damage would. A store opens it
/// and runs the statement inside one of its write transactions.
fn damage_database(test_dir: &TestDir, statement: impl FnOnce(&Store) -> String) -> TestResult {
    let data = test_dir.join("data");
    let armed = Arc::new(Mutex::new(None::<String>));
    let taken = Arc::clone(&armed);
    let store = Store::open_with(
        StoreConfig::new(&data),
        Arc::new(VolumeDiskSpace::new(&data)),
        TestHooks {
            before_commit_sql: Some(Arc::new(move || taken.lock().unwrap().take())),
            ..TestHooks::default()
        },
    )?;
    let statement = statement(&store);
    *armed.lock().unwrap() = Some(statement);
    store
        .writer()
        .submit(WriteCommand::Settings(vec![(
            "test.damage".into(),
            "1".into(),
        )]))?
        .wait()?;
    assert!(armed.lock().unwrap().is_none(), "the damage was done");
    store.shutdown()?;
    Ok(())
}

/// Loses the pages of the full-text table: the store opens it, and each search
/// of it fails.
fn damaged_full_text(store: &Store) -> String {
    let snapshot = store.read().unwrap();
    let instance = snapshot.text().unwrap().lexical.instance().unwrap();
    format!(
        "DELETE FROM lexical_fts_{}_data WHERE id > 10",
        instance.instance_id
    )
}

/// Removes the files of the vector index while the engine runs: it cannot be
/// opened any more.
fn remove_vector_files(test_dir: &TestDir, engine: &Engine) -> TestResult {
    // The checks of the start would find the files gone and make them again.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !engine.store_checks_ended_for_test() {
        assert!(Instant::now() < deadline, "the checks did not end");
        std::thread::yield_now();
    }
    let components = test_dir.join("data").join("index").join("components");
    let mut removed = 0;
    for entry in std::fs::read_dir(components)? {
        std::fs::remove_dir_all(entry?.path())?;
        removed += 1;
    }
    assert!(removed > 0, "the vector index has files of its own");
    Ok(())
}

/// Opens the engine again over a database with the damage.
fn reopened(
    test_dir: &TestDir,
    engine: Engine,
    damage: impl FnOnce(&Store) -> String,
) -> Result<Engine, Box<dyn Error>> {
    engine.shutdown()?;
    damage_database(test_dir, damage)?;
    with_model(test_dir)
}

/// An instance that is being built cannot serve.
fn rebuilding(kind: &'static str) -> impl FnOnce(&Store) -> String {
    move |_| format!("UPDATE index_instances SET state = 'building' WHERE kind = '{kind}'")
}

/// The mark of the store on an instance that failed one of its checks. The
/// names are not rebuilt from it while the engine runs.
fn names_failed_their_check(_: &Store) -> String {
    "UPDATE index_instances SET state = 'invalid' WHERE kind = 'filename'".to_string()
}

fn request(query: &str) -> SearchRequest {
    SearchRequest {
        query: query.to_string(),
        limit: None,
        utc_offset_minutes: None,
        typing: false,
    }
}

/// The updates of a session that ends with its final list.
fn session(engine: &Engine, query: &str) -> Result<Vec<SearchUpdate>, Box<dyn Error>> {
    session_with(engine, query, &SearchSessionOptions::default())
}

fn session_with(
    engine: &Engine,
    query: &str,
    options: &SearchSessionOptions,
) -> Result<Vec<SearchUpdate>, Box<dyn Error>> {
    let session = engine.start_search(&request(query), options)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut updates = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "the session did not end");
        match session.next_timeout(Duration::from_millis(50)) {
            SearchPoll::Update(update) => updates.push(*update),
            SearchPoll::Timeout => {}
            SearchPoll::Finished(outcome) => {
                assert!(
                    matches!(&*outcome, SessionOutcome::Completed { .. }),
                    "{outcome:?}"
                );
                assert!(updates.last().is_some_and(|update| update.is_final));
                return Ok(updates);
            }
        }
    }
}

/// The indexes that an update names as not answering.
fn missing(update: &SearchUpdate) -> Vec<DegradeReason> {
    update
        .events
        .iter()
        .filter_map(|event| match event {
            RankingEvent::Degraded {
                emission, reason, ..
            } => {
                assert_eq!(*emission, update.stage);
                matches!(
                    reason,
                    DegradeReason::NoLexical | DegradeReason::NoNames | DegradeReason::NoVectors
                )
                .then_some(*reason)
            }
            RankingEvent::Stage(_) => None,
        })
        .collect()
}

/// What the final update says of the search by meaning; no other update says
/// it (SPEC-0002-R78).
fn meaning(updates: &[SearchUpdate]) -> Option<MissingMeaning> {
    let (last, before) = updates.split_last().unwrap();
    assert!(before.iter().all(|update| update.meaning.is_none()));
    last.meaning
}

fn wire_meaning(updates: &[SearchUpdate]) -> Option<String> {
    let wire = serde_json::to_value(updates.last().unwrap()).unwrap();
    wire.get("meaning")
        .map(|value| value.as_str().unwrap().to_string())
}

fn stopping_after(stage: Emission) -> SearchSessionOptions {
    SearchSessionOptions {
        stop_after: Some(stage),
        ..SearchSessionOptions::default()
    }
}

fn titles(hits: &[SearchHit]) -> BTreeSet<&str> {
    hits.iter().map(|hit| hit.title.as_str()).collect()
}

/// The retrievers that found any of the hits.
fn found_by(hits: &[SearchHit]) -> BTreeSet<&str> {
    hits.iter()
        .flat_map(|hit| hit.matched.iter().map(String::as_str))
        .collect()
}

/// A search whose vector index does not answer gives what the text and the
/// names find, and each list after the first says why.
fn assert_answers_without_vectors(engine: &Engine) -> TestResult {
    let response = engine.search(&request("notice"))?;
    assert_eq!(
        titles(&response.hits),
        BTreeSet::from(["atlas-notice", "notice"])
    );
    assert_eq!(
        found_by(&response.hits),
        BTreeSet::from(["bm25", "filename"])
    );
    assert!(!response.semantic_used);
    let updates = session(engine, "notice")?;
    for update in &updates {
        let expected: &[DegradeReason] = if update.stage == Emission::Instant {
            &[]
        } else {
            &[DegradeReason::NoVectors]
        };
        assert_eq!(missing(update), expected, "{:?}", update.stage);
        assert!(!update.response.semantic_used);
    }
    assert!(updates.len() > 1);
    assert_eq!(meaning(&updates), Some(MissingMeaning::Failed));
    let last = &updates.last().unwrap().response.hits;
    assert_eq!(titles(last), titles(&response.hits));
    Ok(())
}

// SPEC-0010-R77
#[test]
fn a_search_answers_without_the_vector_index() -> TestResult {
    let (test_dir, engine) = indexed("no-vectors")?;
    let healthy = engine.search(&request("notice"))?;
    assert!(found_by(&healthy.hits).contains("semantic"));
    assert!(healthy.semantic_used);

    remove_vector_files(&test_dir, &engine)?;
    assert_answers_without_vectors(&engine)?;

    // With files of its own: the next start makes the lost ones again.
    let (test_dir, engine) = indexed("vectors-rebuilding")?;
    let engine = reopened(&test_dir, engine, rebuilding("vector"))?;
    assert_answers_without_vectors(&engine)
}

/// A search whose full text does not answer gives what the names and the
/// vectors find.
fn assert_answers_without_full_text(engine: &Engine) -> TestResult {
    let response = engine.search(&request("notice"))?;
    assert!(titles(&response.hits).is_superset(&BTreeSet::from(["atlas-notice", "notice"])));
    assert_eq!(
        found_by(&response.hits),
        BTreeSet::from(["filename", "semantic"])
    );
    for update in session(engine, "notice")? {
        assert_eq!(
            missing(&update),
            [DegradeReason::NoLexical],
            "{:?}",
            update.stage
        );
        assert!(titles(&update.response.hits).contains("notice"));
    }
    Ok(())
}

// SPEC-0010-R77
#[test]
fn a_search_answers_without_the_full_text_index() -> TestResult {
    let (test_dir, engine) = indexed("no-full-text")?;
    let healthy = engine.search(&request("notice"))?;
    assert!(found_by(&healthy.hits).contains("bm25"));

    let engine = reopened(&test_dir, engine, damaged_full_text)?;
    assert_answers_without_full_text(&engine)?;

    let (test_dir, engine) = indexed("full-text-rebuilding")?;
    let engine = reopened(&test_dir, engine, rebuilding("lexical"))?;
    assert_answers_without_full_text(&engine)
}

// SPEC-0010-R77
#[test]
fn a_search_answers_without_the_names() -> TestResult {
    let (test_dir, engine) = indexed("no-names")?;
    let healthy = engine.search(&request("notice"))?;
    assert!(found_by(&healthy.hits).contains("filename"));

    let engine = reopened(&test_dir, engine, names_failed_their_check)?;
    let response = engine.search(&request("notice"))?;
    assert!(titles(&response.hits).contains("atlas-notice"));
    assert_eq!(
        found_by(&response.hits),
        BTreeSet::from(["bm25", "semantic"])
    );
    for update in session(&engine, "notice")? {
        assert_eq!(
            missing(&update),
            [DegradeReason::NoNames],
            "{:?}",
            update.stage
        );
        assert!(titles(&update.response.hits).contains("atlas-notice"));
    }
    Ok(())
}

/// A query that needs the exact set gets no list that the full text did not
/// check.
fn assert_exact_queries_are_empty(engine: &Engine) -> TestResult {
    for query in [
        "\"written notice\"",
        "+notice",
        "notice -budget",
        "notice AND atlas",
        "notice OR budget",
    ] {
        let response = engine.search(&request(query))?;
        assert!(response.hits.is_empty(), "{query}: {:?}", response.hits);
        for update in session(engine, query)? {
            assert!(
                update.response.hits.is_empty(),
                "{query} {:?}",
                update.stage
            );
            assert_eq!(
                missing(&update),
                [DegradeReason::NoLexical],
                "{query} {:?}",
                update.stage
            );
        }
    }
    Ok(())
}

// SPEC-0010-R77, SPEC-0010-R61
#[test]
fn an_exact_search_without_the_full_text_is_empty_and_says_why() -> TestResult {
    let (test_dir, engine) = indexed("exact-no-full-text")?;
    assert!(
        !engine
            .search(&request("\"written notice\""))?
            .hits
            .is_empty()
    );

    let engine = reopened(&test_dir, engine, damaged_full_text)?;
    assert_exact_queries_are_empty(&engine)?;

    let (test_dir, engine) = indexed("exact-full-text-rebuilding")?;
    let engine = reopened(&test_dir, engine, rebuilding("lexical"))?;
    assert_exact_queries_are_empty(&engine)
}

/// What the current thread logs while `run` runs.
fn logged(run: impl FnOnce() -> TestResult) -> Result<String, Box<dyn Error>> {
    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let _all = common::keep_log_statements_on();
    let lines = Lines::default();
    let sink = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, run)?;
    let bytes = lines.0.lock().unwrap().clone();
    Ok(String::from_utf8(bytes)?)
}

#[test]
fn a_line_is_heard_when_another_thread_was_there_first() -> TestResult {
    fn say() {
        tracing::warn!("said");
    }
    let log = logged(|| {
        std::thread::spawn(say).join().unwrap();
        say();
        Ok(())
    })?;
    assert_eq!(log.matches("said").count(), 1, "{log}");
    Ok(())
}

// SPEC-0010-R77
#[test]
fn the_cause_is_logged_once_without_the_query() -> TestResult {
    let (test_dir, engine) = indexed("logged-once")?;
    let engine = reopened(&test_dir, engine, damaged_full_text)?;
    // An exact query meets the damaged index before and during retrieval.
    let log = logged(|| {
        engine.search(&request("\"written notice\" zzsentinel"))?;
        Ok(())
    })?;
    let lines: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("did not answer"))
        .collect();
    assert_eq!(lines.len(), 1, "{log}");
    assert!(lines[0].contains("Lexical"), "{log}");
    assert!(
        !log.contains("zzsentinel") && !log.contains("written"),
        "{log}"
    );
    Ok(())
}

// SPEC-0002-R74
#[test]
fn a_session_says_which_index_did_not_answer() -> TestResult {
    let (test_dir, engine) = indexed("session-says")?;
    for update in session(&engine, "notice")? {
        assert_eq!(missing(&update), [], "{:?}", update.stage);
    }

    let engine = reopened(&test_dir, engine, names_failed_their_check)?;
    remove_vector_files(&test_dir, &engine)?;
    let updates = session(&engine, "notice")?;
    assert_eq!(updates.first().unwrap().stage, Emission::Instant);
    for update in &updates {
        let expected: &[DegradeReason] = if update.stage == Emission::Instant {
            &[DegradeReason::NoNames]
        } else {
            &[DegradeReason::NoNames, DegradeReason::NoVectors]
        };
        assert_eq!(missing(update), expected, "{:?}", update.stage);
    }
    let last = &updates.last().unwrap().response.hits;
    assert_eq!(titles(last), BTreeSet::from(["atlas-notice"]));

    // Without a model nothing asks the vectors, so none is missing, also when
    // their index cannot serve.
    engine.shutdown()?;
    damage_database(&test_dir, rebuilding("vector"))?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    for update in session(&engine, "notice")? {
        assert_eq!(
            missing(&update),
            [DegradeReason::NoNames],
            "{:?}",
            update.stage
        );
    }
    Ok(())
}

/// Scores every passage the same.
struct EqualReranker(ActiveModelDescriptor);

impl EqualReranker {
    fn new() -> Arc<Self> {
        let mut descriptor = FakeEmbedder::new().descriptor.clone();
        descriptor.role = ModelRole::Rerank;
        Arc::new(Self(descriptor))
    }
}

impl CrossEncoderReranker for EqualReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.0
    }

    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        Ok(vec![0.5; passages.len()])
    }
}

// SPEC-0002-R74, SPEC-0002-R61: the live search stops at `Refined`, and the
// upgrade of the same request sends only `Reranked`, from the stored record
// when there is one.
#[test]
fn a_reranked_upgrade_says_which_index_did_not_answer() -> TestResult {
    let (test_dir, engine) = indexed("upgrade-says")?;
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    engine.set_reranker_for_test(Some(EqualReranker::new()));
    let live = SearchSessionOptions {
        stop_after: Some(Emission::Refined),
        ..SearchSessionOptions::default()
    };
    let query = "written notice period";
    let upgrade = |expected: &[DegradeReason]| -> TestResult {
        let updates = session(&engine, query)?;
        let last = updates.last().unwrap();
        assert_eq!(last.stage, Emission::Reranked);
        assert_eq!(missing(last), expected);
        Ok(())
    };

    session_with(&engine, query, &live)?;
    let reads = engine.session_store_reads_for_test();
    upgrade(&[])?;
    assert_eq!(
        engine.session_store_reads_for_test(),
        reads,
        "the upgrade was served from the stored record"
    );

    // A record of before is not served after a list that lacks an index.
    session_with(&engine, query, &live)?;
    remove_vector_files(&test_dir, &engine)?;
    let updates = session_with(&engine, query, &live)?;
    assert_eq!(missing(updates.last().unwrap()), [DegradeReason::NoVectors]);
    upgrade(&[DegradeReason::NoVectors])?;
    upgrade(&[DegradeReason::NoVectors])
}

// SPEC-0002-R78
#[test]
fn an_update_says_when_meaning_covers_only_part() -> TestResult {
    let (test_dir, engine) = indexed("meaning-partial")?;
    let updates = session(&engine, "notice")?;
    assert_eq!(meaning(&updates), None);
    assert_eq!(wire_meaning(&updates), None, "an absent value has no key");

    let engine = reopened(&test_dir, engine, |_| {
        "UPDATE root_semantic SET embedded = passages - 1".to_string()
    })?;
    // Also with a filter.
    for query in ["notice", "ext:txt notice"] {
        let updates = session(&engine, query)?;
        assert_eq!(meaning(&updates), Some(MissingMeaning::Partial), "{query}");
        assert_eq!(wire_meaning(&updates).as_deref(), Some("partial"));
    }
    let to_hybrid = session_with(&engine, "notice", &stopping_after(Emission::Hybrid))?;
    assert_eq!(meaning(&to_hybrid), Some(MissingMeaning::Partial));

    // A pass that is not meant to ask by meaning says nothing of it.
    let instant = session_with(&engine, "notice", &stopping_after(Emission::Instant))?;
    assert_eq!(meaning(&instant), None);
    let mut config = RankingConfig::default();
    config.candidate.dense = 0;
    engine.set_ranking_config(config)?;
    assert_eq!(meaning(&session(&engine, "notice")?), None);
    Ok(())
}

// SPEC-0002-R78
#[test]
fn an_update_says_when_meaning_is_not_ready() -> TestResult {
    // No model is loaded or installed.
    let test_dir = TestDir::new("meaning-no-model")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join(CORPUS[0].0), CORPUS[0].1)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&root)?;
    let updates = session(&engine, "notice")?;
    assert_eq!(meaning(&updates), Some(MissingMeaning::NotReady));
    assert_eq!(wire_meaning(&updates).as_deref(), Some("not_ready"));
    let instant = session_with(&engine, "notice", &stopping_after(Emission::Instant))?;
    assert_eq!(meaning(&instant), None);

    // The vectors of the index are of another model. A paused engine makes
    // none of its own for the new one.
    let (test_dir, engine) = indexed("meaning-other-model")?;
    engine.index_control().set_mode(GovernorMode::Paused)?;
    engine.shutdown()?;
    let engine = with_embedder(&test_dir, FakeEmbedder::with("other-space", false))?;
    let updates = session(&engine, "notice")?;
    assert_eq!(meaning(&updates), Some(MissingMeaning::NotReady));
    Ok(())
}

// SPEC-0002-R78
#[test]
fn a_failed_query_vector_is_said() -> TestResult {
    let failing = FakeEmbedder::with("fake-space", true);
    let (_test_dir, engine) = indexed_with("meaning-failed", failing)?;
    let updates = session(&engine, "notice")?;
    assert_eq!(meaning(&updates), Some(MissingMeaning::Failed));
    assert_eq!(wire_meaning(&updates).as_deref(), Some("failed"));
    assert!(
        !updates.last().unwrap().response.hits.is_empty(),
        "it fails no search"
    );

    // The upgrade makes no vector of its own, and says the same.
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    engine.set_reranker_for_test(Some(EqualReranker::new()));
    session_with(
        &engine,
        "written notice period",
        &stopping_after(Emission::Refined),
    )?;
    let reads = engine.session_store_reads_for_test();
    let upgrade = session(&engine, "written notice period")?;
    assert_eq!(engine.session_store_reads_for_test(), reads);
    assert_eq!(upgrade.last().unwrap().stage, Emission::Reranked);
    assert_eq!(meaning(&upgrade), Some(MissingMeaning::Failed));
    Ok(())
}

// SPEC-0010-R77
#[test]
fn a_search_that_no_index_can_answer_fails() -> TestResult {
    let (test_dir, engine) = indexed("no-index")?;
    let engine = reopened(&test_dir, engine, |_| {
        "UPDATE index_instances SET state = 'building'".to_string()
    })?;
    assert!(matches!(
        engine.search(&request("notice")),
        Err(seeky_engine::EngineError::Storage(_))
    ));
    let session = engine.start_search(&request("notice"), &SearchSessionOptions::default())?;
    loop {
        match session.next() {
            SearchPoll::Update(update) => panic!("a list from no index: {:?}", update.stage),
            SearchPoll::Timeout => {}
            SearchPoll::Finished(outcome) => {
                assert!(
                    matches!(&*outcome, SessionOutcome::Failed { .. }),
                    "{outcome:?}"
                );
                return Ok(());
            }
        }
    }
}

/// SPEC-0010-R96: a filtered search reads the text of its candidates only.
/// Every other passage here has text that cannot be read.
#[test]
fn a_filtered_search_reads_no_text_beyond_its_candidates() -> TestResult {
    let test_dir = TestDir::new("filtered-reads")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    for (file, text) in [
        // The best of the two files that pass the filter.
        ("kept.md", "Budget, budget, and budget."),
        // It passes, and the depth cuts it.
        (
            "cut.md",
            "A long note about many things and one budget at the end.",
        ),
        // The filter leaves it out.
        ("left-out.txt", "Budget, budget, budget, budget."),
    ] {
        std::fs::write(root.join(file), text)?;
    }
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&root)?;
    engine.shutdown()?;
    damage_database(&test_dir, |_| {
        "UPDATE passages SET text_zstd = x'00'
         WHERE file_id NOT IN (SELECT id FROM files WHERE rel_path = 'kept.md')"
            .to_string()
    })?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let mut config = RankingConfig::default();
    config.candidate.lexical = 1;
    engine.set_ranking_config(config)?;

    let limited = |query: &str| SearchRequest {
        limit: Some(10),
        ..request(query)
    };
    let options = SearchOptions {
        mode: SearchMode::Evaluation,
        filters: None,
        telemetry: false,
    };
    // A filter typed in the query, and the exact set of a strict operator and
    // of a phrase.
    for query in ["budget ext:md", "+budget ext:md", "\"budget\" ext:md"] {
        let found = engine.search_ranked(&limited(query), &options)?;
        let paths: Vec<&str> = found
            .outcome
            .response
            .hits
            .iter()
            .map(|hit| hit.path.as_str())
            .collect();
        assert_eq!(paths.len(), 1, "{query}");
        assert!(paths[0].ends_with("kept.md"), "{query}");
    }
    // The damage is real: a search that may show another file reads it.
    assert!(engine.search_ranked(&limited("budget"), &options).is_err());
    engine.shutdown()?;
    Ok(())
}
