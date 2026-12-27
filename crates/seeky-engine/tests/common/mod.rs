#![allow(dead_code)]
#![allow(clippy::unwrap_used)]

use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractedDocument,
    ExtractionService,
};
use seeky_engine::{
    Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress, PIPELINE_VERSION,
    QueryEmbeddingProbe, SearchRequest,
};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fs::FileTimes;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

pub mod model;
pub mod ocr;
#[path = "../../src/indexing/fake_volume.rs"]
pub mod volume;

pub type TestResult = Result<(), Box<dyn Error>>;

const POC_COMMIT: &str = "5943bc61a3354978fe93750af71c1a3a3d16eb44";
const QUERIES: &[&str] = &[
    "renewal",
    "written notice",
    "annual budget",
    "semantic chunks",
    "sample",
    "budget OR (atlas*",
    "contrato",
    "orçamento anual",
    "Renovação",
    "local documents",
    "thirty days",
    "zzyzx quaternion",
];

/// Hold this while a test listens to what its own thread logs.
///
/// `tracing` remembers for each log statement whether anybody listens. While
/// there is one listener, the first thread that reaches the statement decides
/// it for all threads, and the thread of another test has no listener. With
/// this second one, which wants everything, every statement stays on.
pub fn keep_log_statements_on() -> tracing::Dispatch {
    tracing::Dispatch::new(tracing_subscriber::registry())
}

/// Rename a file or folder of the fixture. Windows refuses to rename a folder
/// while any process has a file open below it, and a virus scanner opens new
/// files for a moment.
pub fn rename_on_disk(from: &Path, to: &Path) -> std::io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match std::fs::rename(from, to) {
            Err(error)
                if error.kind() == std::io::ErrorKind::PermissionDenied
                    && Instant::now() < deadline =>
            {
                std::thread::yield_now();
            }
            result => return result,
        }
    }
}

/// Poll until `condition` holds; false when it never does.
///
/// The limit is only there so that a broken program does not hang the suite:
/// on a busy computer the work takes much longer than alone. The sleep is a
/// poll, not a synchronization; a busy loop takes processor time from the
/// engine that it waits for.
pub fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    condition()
}

#[derive(Clone, Copy)]
pub enum Mode {
    Lexical,
    HybridCpu,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Lexical => "lexical",
            Self::HybridCpu => "hybrid-cpu",
        }
    }

    fn backend(self) -> &'static str {
        match self {
            Self::Lexical => "lexical-only",
            Self::HybridCpu => "CPU",
        }
    }

    fn tolerance(self) -> f64 {
        match self {
            Self::Lexical => 1e-9,
            Self::HybridCpu => 1e-6,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    poc_commit: String,
    backend: String,
    /// The embedding model of a hybrid file: another model gives another order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    pub seeky_version: String,
    /// The `PIPELINE_VERSION` whose order the file holds (SPEC-0002-R4, §5.5).
    pub golden_baseline_version: u32,
    pub queries: Vec<QuerySnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QuerySnapshot {
    pub query: String,
    pub hits: Vec<HitSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HitSnapshot {
    rank: usize,
    path: String,
    start: i64,
    end: i64,
    page: Option<i64>,
    matched: Vec<String>,
    pub score: f64,
}

pub struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}

    fn index_health(&self, _health: &IndexHealth) {}
}

#[derive(Default)]
pub struct RecordingEvents {
    pub progress: Mutex<Vec<IndexProgress>>,
    pub health: Mutex<Vec<IndexHealth>>,
    engine: OnceLock<Engine>,
    cancel_next_progress: AtomicBool,
    active_indexing: AtomicUsize,
    max_active_indexing: AtomicUsize,
}

impl RecordingEvents {
    pub fn attach(&self, engine: Engine) {
        let _ = self.engine.set(engine);
    }

    pub fn cancel_on_next_progress(&self) {
        self.cancel_next_progress.store(true, Ordering::SeqCst);
    }

    pub fn max_active_indexing(&self) -> usize {
        self.max_active_indexing.load(Ordering::SeqCst)
    }
}

impl EngineEvents for RecordingEvents {
    fn index_progress(&self, progress: &IndexProgress) {
        self.progress.lock().unwrap().push(progress.clone());
        if self.cancel_next_progress.swap(false, Ordering::SeqCst)
            && let Some(engine) = self.engine.get()
        {
            engine.cancel_indexing();
        }
    }

    fn index_health(&self, health: &IndexHealth) {
        self.health.lock().unwrap().push(health.clone());
        if health.indexing {
            let active = self.active_indexing.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active_indexing.fetch_max(active, Ordering::SeqCst);
        } else {
            let _ = self
                .active_indexing
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |active| {
                    Some(active.saturating_sub(1))
                });
        }
    }
}

/// The product's extraction. It notes the files it is given, and one that has
/// begun does not end while the gate is locked.
pub struct GatedExtraction {
    inner: seeky_extract::InProcessExtraction,
    pub gate: Mutex<()>,
    given: Mutex<Vec<PathBuf>>,
}

impl GatedExtraction {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: seeky_extract::InProcessExtraction::new(),
            gate: Mutex::new(()),
            given: Mutex::new(Vec::new()),
        })
    }

    /// Every file it was given, in order.
    pub fn given(&self) -> Vec<PathBuf> {
        self.given.lock().unwrap().clone()
    }
}

impl ExtractionService for GatedExtraction {
    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        self.given.lock().unwrap().push(input.path.to_path_buf());
        drop(self.gate.lock().unwrap());
        self.inner.extract(input, limits, cancel)
    }

    fn recipe_versions(
        &self,
        format: DocumentFormat,
        extension: &str,
    ) -> Option<seeky_core::RecipeVersions> {
        self.inner.recipe_versions(format, extension)
    }
}

static NEXT_TEST_DIR: AtomicUsize = AtomicUsize::new(0);

pub struct TestDir(pub PathBuf);

impl TestDir {
    pub fn new(name: &str) -> Result<Self, Box<dyn Error>> {
        let sequence = NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "seeky-engine-{name}-{}-{sequence}",
            std::process::id()
        ));
        if path.exists() {
            std::fs::remove_dir_all(&path)?;
        }
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    pub fn join(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn repo_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

pub fn config(test_dir: &TestDir) -> EngineConfig {
    EngineConfig {
        data_dir: test_dir.join("data"),
        resource_dir: None,
    }
}

/// Wait for the background work of a source-code or image switch.
pub fn settle_class_changes(engine: &Engine) {
    assert!(
        engine.wait_for_class_changes(Duration::from_secs(30)),
        "the class change did not settle"
    );
}

pub fn lexical_engine(
    test_dir: &TestDir,
    events: Arc<dyn EngineEvents>,
) -> Result<Engine, Box<dyn Error>> {
    Ok(Engine::open_lexical_for_test(config(test_dir), events)?)
}

/// Write a minimal, valid Model Manifest v1 directory for hardware-free tests.
pub fn write_manifest_fixture(test_dir: &TestDir) -> Result<PathBuf, Box<dyn Error>> {
    let dir = test_dir.join("model");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("text_fp32.onnx"), b"first-model-bytes")?;
    std::fs::write(
        dir.join("tokenizer.json"),
        b"{\"version\":\"1.0\",\"model\":{}}",
    )?;
    std::fs::write(
        dir.join("parity_text.jsonl"),
        b"{\"id\":\"p0\",\"kind\":\"query\",\"text\":\"hello\",\"expected\":[1.0,0.0,0.0,0.0]}\n",
    )?;
    std::fs::write(dir.join("LICENSE.txt"), b"fixture license\n")?;
    std::fs::write(dir.join("NOTICE.txt"), b"fixture notice\n")?;
    write_manifest_json(&dir)?;
    Ok(dir)
}

/// Rewrite the weights file and the manifest digest together.
pub fn rewrite_manifest_weights(dir: &Path, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    std::fs::write(dir.join("text_fp32.onnx"), bytes)?;
    write_manifest_json(dir)
}

fn artifact(dir: &Path, relative: &str) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(dir.join(relative)).expect("fixture artifact");
    serde_json::json!({
        "path": relative,
        "bytes": bytes.len(),
        "sha256": format!("{:x}", Sha256::digest(&bytes)),
    })
}

fn write_manifest_json(dir: &Path) -> Result<(), Box<dyn Error>> {
    let weights = artifact(dir, "text_fp32.onnx");
    let tokenizer = artifact(dir, "tokenizer.json");
    let parity = artifact(dir, "parity_text.jsonl");
    let license = artifact(dir, "LICENSE.txt");
    let notice = artifact(dir, "NOTICE.txt");
    let manifest = serde_json::json!({
        "schema_version": 1,
        "id": "embed/fixture/v1",
        "revision": "r1",
        "role": "embedding",
        "modalities": ["text"],
        "space_id": "fixture/r1",
        "default_channel": "text",
        "languages": ["en"],
        "license": {
            "spdx": "MIT",
            "status": "allowed",
            "license_file": license["path"],
            "notice_file": notice["path"],
            "upstream_url": null,
            "use_policy_note": null
        },
        "components": [{
            "name": "text",
            "modality": "text",
            "io": {
                "inputs": [
                    {"name": "input_ids", "dtype": "i64", "role": "input_ids"},
                    {"name": "attention_mask", "dtype": "i64", "role": "attention_mask"}
                ],
                "outputs": [{"name": "sentence_embedding", "dtype": "f32", "role": "embeddings"}],
                "pooling": "in_graph",
                "normalize": true,
                "metric": "cosine",
                "dimension": 4,
                "truncatable_to": [],
                "output_activation": "none"
            },
            "tokenizer": {
                "revision": "fixture-tokenizer",
                "files": [{"path": tokenizer["path"], "bytes": tokenizer["bytes"], "sha256": tokenizer["sha256"]}],
                "padding_side": "right",
                "pad_id": 1,
                "bos_id": 0,
                "eos_id": 2,
                "max_tokens": 64,
                "add_special_tokens": true,
                "pair_format": null
            },
            "prompts": {"query": null, "passage": null, "instruction": null, "fixed_transcription_prompt": null},
            "image_preprocessing": null,
            "decode": null,
            "variants": [{
                "variant_id": "fp32-cpu",
                "precision": "fp32",
                "providers": ["cpu"],
                "shape_mode": {"kind": "dynamic"},
                "files": [{"path": weights["path"], "bytes": weights["bytes"], "sha256": weights["sha256"]}],
                "parity_group": "pg-fixture",
                "ep_hints": null
            }],
            "parity": {
                "vectors_file": {"path": parity["path"], "bytes": parity["bytes"], "sha256": parity["sha256"]},
                "reference_precision": "fp32",
                "metric": "cosine",
                "load_check_tolerance": 0.99,
                "thresholds": {
                    "min_mean_cosine": 0.99,
                    "min_neighbor_recall_at_100": 0.98,
                    "max_ndcg10_drop_points": 0.5,
                    "min_kendall_tau_b": null,
                    "max_cer_delta_points": null,
                    "min_cross_modal_recall_at_10": null
                }
            }
        }]
    });
    std::fs::write(
        dir.join("model.json"),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    Ok(())
}

/// [`write_manifest_fixture`] as a reranker pack: the same files, with the
/// manifest of a cross-encoder.
pub fn write_reranker_fixture(test_dir: &TestDir) -> Result<PathBuf, Box<dyn Error>> {
    let dir = write_manifest_fixture(test_dir)?;
    let path = dir.join("model.json");
    let mut manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    manifest["id"] = "rerank/fixture".into();
    manifest["role"] = "rerank".into();
    manifest["space_id"] = serde_json::Value::Null;
    manifest["default_channel"] = serde_json::Value::Null;
    let component = &mut manifest["components"][0];
    component["name"] = "cross_encoder".into();
    component["prompts"] = serde_json::Value::Null;
    component["tokenizer"]["pair_format"] = "tokenizer_pair".into();
    let io = &mut component["io"];
    io["outputs"] = serde_json::json!([{"name": "logits", "dtype": "f32", "role": "logits"}]);
    io["pooling"] = "none".into();
    io["normalize"] = false.into();
    io["metric"] = serde_json::Value::Null;
    io["dimension"] = serde_json::Value::Null;
    let parity = &mut component["parity"];
    parity["metric"] = "logit_delta".into();
    parity["load_check_tolerance"] = 0.01.into();
    parity["thresholds"]["min_mean_cosine"] = serde_json::Value::Null;
    parity["thresholds"]["min_neighbor_recall_at_100"] = serde_json::Value::Null;
    parity["thresholds"]["max_ndcg10_drop_points"] = serde_json::Value::Null;
    parity["thresholds"]["min_kendall_tau_b"] = 0.95.into();
    std::fs::write(&path, serde_json::to_string_pretty(&manifest)?)?;
    Ok(dir)
}

pub fn write_documents(root: &Path, count: usize) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(root)?;
    for index in 0..count {
        std::fs::write(
            root.join(format!("document-{index:02}.txt")),
            format!(
                "Document {index} contains a private-document-token and enough text for lexical indexing."
            ),
        )?;
    }
    Ok(())
}

fn golden_corpus(test_dir: &TestDir) -> Result<PathBuf, Box<dyn Error>> {
    let source = std::fs::canonicalize(repo_path("apps/desktop/demo"))?;
    // The filename channel matches the full indexed path. A synthetic stable
    // parent reproduces the capture's "Documents" path component on every OS
    // without depending on the runner's user profile.
    let corpus = test_dir.join("Documents").join("demo");
    std::fs::create_dir_all(&corpus)?;
    let modified = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let destination = corpus.join(entry.file_name());
            std::fs::copy(entry.path(), &destination)?;
            let file = std::fs::OpenOptions::new().write(true).open(&destination)?;
            file.set_times(FileTimes::new().set_modified(modified))?;
        }
    }
    Ok(std::fs::canonicalize(corpus)?)
}

pub fn run_golden(mode: Mode) -> TestResult {
    let test_dir = TestDir::new(mode.name())?;
    let demo = golden_corpus(&test_dir)?;
    let events = Arc::new(NoopEvents);
    let engine = match mode {
        Mode::Lexical => lexical_engine(&test_dir, events)?,
        #[cfg(feature = "hw-tests")]
        Mode::HybridCpu => {
            // SPEC-0005-R19: the pack that the application installs, from the
            // directory that the developer names.
            let manifest = std::env::var_os("SEEKY_MODEL_DIR")
                .map(PathBuf::from)
                .ok_or("set SEEKY_MODEL_DIR to the pack of the default embedding model")?;
            let ort_library = seeky_engine::test_model::ort_library()
                .ok_or("set SEEKY_ORT_LIB to the ONNX Runtime library")?;
            let engine = Engine::open_with_paths_for_test(
                config(&test_dir),
                events,
                Some(manifest),
                Some(ort_library),
            )?;
            engine.set_backend(seeky_engine::Backend::Cpu)?;
            engine
        }
        #[cfg(not(feature = "hw-tests"))]
        Mode::HybridCpu => {
            return Err("hybrid mode needs --features hw-tests".into());
        }
    };
    engine.index_path(&demo)?;
    let model = match engine.probe_query_embedding("golden")? {
        QueryEmbeddingProbe::Available { model, .. } => {
            Some(format!("{} {}", model.id, model.variant))
        }
        QueryEmbeddingProbe::Unavailable => None,
    };

    let mut queries = Vec::with_capacity(QUERIES.len());
    for query in QUERIES {
        let response = engine.search(&SearchRequest {
            query: (*query).to_string(),
            limit: Some(20),
            utc_offset_minutes: None,
            typing: false,
        })?;
        match mode {
            Mode::Lexical => assert!(!response.semantic_used),
            Mode::HybridCpu => assert!(response.semantic_used),
        }
        let hits = response
            .hits
            .iter()
            .enumerate()
            .map(|(index, hit)| {
                let path = Path::new(&hit.path).strip_prefix(&demo)?;
                Ok(HitSnapshot {
                    rank: index + 1,
                    path: path.to_string_lossy().replace('\\', "/"),
                    start: hit.start,
                    end: hit.end,
                    page: hit.page,
                    matched: hit.matched.clone(),
                    score: hit.score,
                })
            })
            .collect::<Result<Vec<_>, std::path::StripPrefixError>>()?;
        queries.push(QuerySnapshot {
            query: (*query).to_string(),
            hits,
        });
    }
    engine.shutdown()?;

    let actual = Snapshot {
        poc_commit: POC_COMMIT.to_string(),
        backend: mode.backend().to_string(),
        model,
        seeky_version: env!("CARGO_PKG_VERSION").to_string(),
        golden_baseline_version: PIPELINE_VERSION,
        queries,
    };
    let expected = committed_snapshot(mode)?;
    // `SEEKY_GOLDEN_CAPTURE=1` writes the snapshot of this run instead of
    // comparing (SPEC-0002 §5.5). It is never set by CI.
    if std::env::var_os("SEEKY_GOLDEN_CAPTURE").is_some_and(|value| value == "1") {
        check_capture(mode, &expected, &actual)?;
        std::fs::write(
            golden_path(mode),
            format!(
                "{pretty}\n",
                pretty = serde_json::to_string_pretty(&actual)?
            ),
        )?;
        return Ok(());
    }
    compare(mode, &expected, &actual)
}

fn golden_path(mode: Mode) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(format!("{}.json", mode.name()))
}

/// The golden file of `mode`, as committed.
pub fn committed_snapshot(mode: Mode) -> Result<Snapshot, Box<dyn Error>> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        golden_path(mode),
    )?)?)
}

/// SPEC-0002-R4: a golden file with another order needs a higher
/// [`PIPELINE_VERSION`]. The same order may be captured again under its number,
/// as each release does.
pub fn check_capture(mode: Mode, previous: &Snapshot, next: &Snapshot) -> TestResult {
    let (old, new) = (
        previous.golden_baseline_version,
        next.golden_baseline_version,
    );
    if new < old {
        return Err(format!("PIPELINE_VERSION went back from {old} to {new}").into());
    }
    if new == old {
        compare_order(mode, previous, next).map_err(|error| {
            format!("another order needs a PIPELINE_VERSION above {old}: {error}")
        })?;
    }
    Ok(())
}

fn compare(mode: Mode, expected: &Snapshot, actual: &Snapshot) -> TestResult {
    assert_eq!(expected.poc_commit, actual.poc_commit);
    assert_eq!(expected.backend, actual.backend);
    assert_eq!(
        expected.model, actual.model,
        "a hybrid file belongs to one model"
    );
    assert_eq!(expected.seeky_version, actual.seeky_version);
    assert_eq!(
        expected.golden_baseline_version, actual.golden_baseline_version,
        "a snapshot is compared within one versioned baseline"
    );
    let asked = |snapshot: &Snapshot| -> Vec<String> {
        snapshot
            .queries
            .iter()
            .map(|query| query.query.clone())
            .collect()
    };
    assert_eq!(asked(expected), asked(actual));
    compare_order(mode, expected, actual)
}

/// Compare the lists of the queries that both snapshots have.
fn compare_order(mode: Mode, expected: &Snapshot, actual: &Snapshot) -> TestResult {
    for expected_query in &expected.queries {
        let Some(actual_query) = actual
            .queries
            .iter()
            .find(|query| query.query == expected_query.query)
        else {
            continue;
        };
        let (before, now) = (expected_query.hits.len(), actual_query.hits.len());
        if before != now {
            return Err(format!(
                "result count changed for {:?}: {before} before, {now} now",
                expected_query.query
            )
            .into());
        }
        compare_hits(mode, expected_query, actual_query)?;
    }
    Ok(())
}

fn compare_hits(mode: Mode, expected: &QuerySnapshot, actual: &QuerySnapshot) -> TestResult {
    let mut start = 0;
    while start < expected.hits.len() {
        let mut end = start + 1;
        while end < expected.hits.len()
            && (expected.hits[end].score - expected.hits[start].score).abs() <= mode.tolerance()
        {
            end += 1;
        }
        let mut used = vec![false; end - start];
        for expected_hit in &expected.hits[start..end] {
            let found = actual.hits[start..end]
                .iter()
                .enumerate()
                .find(|(actual_offset, actual_hit)| {
                    !used[*actual_offset]
                        && expected_hit.path == actual_hit.path
                        && expected_hit.start == actual_hit.start
                        && expected_hit.end == actual_hit.end
                        && expected_hit.page == actual_hit.page
                        && expected_hit.matched == actual_hit.matched
                        && (expected_hit.score - actual_hit.score).abs() <= mode.tolerance()
                })
                .map(|(actual_offset, _)| actual_offset);
            let Some(actual_offset) = found else {
                return Err(format!(
                    "golden ranking changed for {:?}: expected {expected_hit:?}, actual group {:?}",
                    expected.query,
                    &actual.hits[start..end]
                )
                .into());
            };
            used[actual_offset] = true;
        }
        start = end;
    }
    for (index, hit) in actual.hits.iter().enumerate() {
        assert_eq!(hit.rank, index + 1);
    }
    Ok(())
}

/// CRC-32 (IEEE) of `data`, for the stored ZIP writer.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Minimal zero-dependency ZIP archive writer (stored entries) for integration tests.
pub fn write_stored_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let offset = out.len() as u32;
        let checksum = crc32(data);
        let len = data.len() as u32;

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&checksum.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&checksum.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // End of central directory
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    std::fs::write(path, out).expect("write zip");
}

/// An uncompressed BMP of one bit for each pixel, every pixel of `rgb`: a
/// large picture in a small file.
pub fn one_color_bmp(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    let pixels = width.div_ceil(32) * 4 * height;
    let offset = 14 + 40 + 8_u32;
    let mut out = b"BM".to_vec();
    for field in [offset + pixels, 0, offset, 40, width, height] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    // One plane, one bit, no compression, and two colours in the palette.
    out.extend_from_slice(&[1, 0, 1, 0]);
    for field in [0, pixels, 0, 0, 2, 0_u32] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    let [red, green, blue] = rgb;
    out.extend_from_slice(&[0, 0, 0, 0, blue, green, red, 0]);
    out.resize((offset + pixels) as usize, 0xFF);
    out
}

/// The side of a page of [`tiff_of`], in pixels.
pub const TIFF_PAGE_SIDE: u32 = 160;

/// A little-endian TIFF of uncompressed pages, each of one colour. The strip
/// of a `None` page lies past the end of the file: a damaged page.
pub fn tiff_of(pages: &[Option<[u8; 3]>]) -> Vec<u8> {
    let length = TIFF_PAGE_SIDE * TIFF_PAGE_SIDE * 3;
    let mut out = b"II*\0\0\0\0\0".to_vec();
    // Where the offset of the next directory is to be written.
    let mut link = 4;
    for colour in pages {
        let strip = colour.map_or(u32::MAX - length, |colour| {
            let at = out.len() as u32;
            out.extend(colour.iter().cycle().take(length as usize));
            at
        });
        let bits = out.len() as u32;
        out.extend_from_slice(&[8, 0, 8, 0, 8, 0]);
        let directory = out.len() as u32;
        out[link..link + 4].copy_from_slice(&directory.to_le_bytes());
        // Tag, type (3 is SHORT, 4 is LONG), count, value.
        let tags: [(u16, u16, u32, u32); 9] = [
            (256, 4, 1, TIFF_PAGE_SIDE),
            (257, 4, 1, TIFF_PAGE_SIDE),
            (258, 3, 3, bits),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, strip),
            (277, 3, 1, 3),
            (278, 4, 1, TIFF_PAGE_SIDE),
            (279, 4, 1, length),
        ];
        out.extend_from_slice(&(tags.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in tags {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        link = out.len();
        out.extend_from_slice(&[0; 4]);
    }
    out
}
