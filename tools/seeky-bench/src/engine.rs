//! Engine adapter, index lifecycle, query execution helpers, and the index
//! metadata sidecar (SPEC-0003 R17).

use crate::corpus::Corpus;
use crate::environment::RunConfig;
use crate::{Failure, Result};
use seeky_engine::{
    Backend, DepthReport, Engine, EngineConfig, EngineEvents, FilterReport, FolderFilter,
    IndexHealth, IndexProgress, MetadataFilter, SearchOptions, SearchOutcome, SearchPoll,
    SearchRequest, SearchSessionOptions, SessionOutcome, Supersession,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Sidecar filename inside the data directory.
pub const SIDECAR_NAME: &str = "index.metadata.json";

/// A documented development path (`SEEKY_MODEL_DIR`, `SEEKY_ORT_LIB`), read by
/// the harness and passed to the engine because a release build of the engine
/// reads no path override (SPEC-0013-R22).
fn dev_path(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable).map(PathBuf::from)
}

/// The resource directory the engine resolves a bundled tier-0 library from
/// (SPEC-0013-R24). The harness points it at the directory holding the PDFium
/// library a runner provided, so a release build needs no path override.
fn harness_resource_dir() -> Option<PathBuf> {
    std::env::var_os("SEEKY_PDFIUM_DLL")
        .map(PathBuf::from)
        .and_then(|library| library.parent().map(Path::to_path_buf))
}

/// Sidecar path for a data directory.
pub fn sidecar_path(data_dir: &Path) -> PathBuf {
    data_dir.join(SIDECAR_NAME)
}

/// Index counts bound into the sidecar.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexCounts {
    /// Indexed documents.
    pub documents: i64,
    /// Indexed chunks.
    pub chunks: i64,
}

/// Index timings bound into the sidecar.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexTimings {
    /// Wall-clock indexing duration.
    pub elapsed_ms: u64,
}

/// Index metadata sidecar (never contains paths).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexMetadata {
    /// Schema version.
    pub schema_version: u32,
    /// Dataset ID.
    pub corpus_id: String,
    /// Dataset corpus hash.
    pub corpus_hash: String,
    /// Code configuration.
    pub code_enabled: bool,
    /// Engine config snapshot SHA-256.
    pub config_hash: String,
    /// Active model hashes.
    pub models: Vec<crate::environment::SnapshotModel>,
    /// Counts.
    pub counts: IndexCounts,
    /// Timings.
    pub timings: IndexTimings,
    /// Corpus-relative root labels.
    pub roots: Vec<String>,
}

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}

    fn index_health(&self, _health: &IndexHealth) {}
}

/// The engine operations [`EngineAdapter::open_with_events`] performs before an
/// `Auto` speed check reads the installed components (SPEC-0002-R4,
/// SPEC-0012-R4/R5).
///
/// The measurement reads the ranking configuration, the reranker pack, and the
/// OCR pack from the engine, so all three must be registered first; a native
/// trait keeps that order testable without inference hardware.
trait MeasurementInputs {
    /// Apply the run's `RankingConfig` document.
    fn apply_ranking(&self, document: &str) -> Result<()>;
    /// Name the provisioned reranker pack, if any.
    fn register_reranker_pack(&self, dir: Option<PathBuf>);
    /// Load the installed or harness-named OCR pack, if any.
    fn register_ocr_pack(&self, dir: Option<PathBuf>) -> Result<()>;
    /// Seed the measurement table when the run asked for a measured `Auto`.
    fn benchmark(&self) -> Result<()>;
}

/// Register every component an `Auto` measurement reads, then measure
/// (`measured_auto` runs only).
///
/// Order matters and is the defect this pins: `benchmark_providers` measures
/// the reranker and OCR packs the engine has been told about, so registering
/// them afterwards made `measured_auto` silently fall back to CPU for both.
fn register_then_measure(inputs: &dyn MeasurementInputs, config: &RunConfig) -> Result<()> {
    // The ranking configuration is applied before the snapshot is taken, before
    // any measurement, and before any search, so the schema-2 `ranking` object
    // (version and digest) names the variant the run actually executes
    // (SPEC-0010-R4, SPEC-0002-R42/R43). The engine validates every range; a
    // rejection stops the run before a query is issued.
    if let Some(document) = &config.ranking {
        inputs.apply_ranking(document)?;
    }
    // WP-4.8: a release engine reads no path override (SPEC-0013-R22), so the
    // harness names the provisioned reranker pack here. No pack named is a typed
    // no-op, and `ranking.rerank.enabled` decides whether it is used.
    inputs.register_reranker_pack(dev_path("SEEKY_RERANK_DIR"));
    // A release engine reads no path override either (SPEC-0009-R14,
    // SPEC-0013-R22), so the harness forwards `SEEKY_OCR_DIR` explicitly and
    // falls back to the engine's installed-asset set when unset. No pack is a
    // typed no-op.
    inputs.register_ocr_pack(dev_path("SEEKY_OCR_DIR"))?;
    if config.measured_auto {
        inputs.benchmark()?;
        // Measuring releases a resident reranker so the next load picks the
        // provider the measurement just chose (SPEC-0012-R51). The timed
        // searches are that next load, and a session that finds no model skips
        // the reranked stage, so the harness registers the pack again here
        // instead of paying the reload inside the measured window (S6.4).
        inputs.register_reranker_pack(dev_path("SEEKY_RERANK_DIR"));
    }
    Ok(())
}

/// [`MeasurementInputs`] over a live engine.
struct BenchInputs<'a> {
    engine: &'a Engine,
}

impl MeasurementInputs for BenchInputs<'_> {
    fn apply_ranking(&self, document: &str) -> Result<()> {
        let supported = self.engine.ranking_config().version;
        let ranking = serde_json::from_str(document)
            .map_err(|error| Failure::usage(format!("invalid --config ranking: {error}")))?;
        self.engine
            .set_ranking_config(ranking)
            .map_err(|error| Failure::usage(format!("invalid --config ranking: {error}")))?;
        if self.engine.ranking_config().version != supported {
            return Err(Failure::usage(
                "--config ranking version does not match this build",
            ));
        }
        Ok(())
    }

    fn register_reranker_pack(&self, dir: Option<PathBuf>) {
        self.engine.set_reranker_pack_for_test(dir);
    }

    fn register_ocr_pack(&self, dir: Option<PathBuf>) -> Result<()> {
        let outcome = match dir {
            Some(dir) => self.engine.set_ocr_pack_for_test(Some(dir)),
            None => self.engine.load_installed_ocr(),
        };
        outcome.map(|_installed| ()).map_err(|error| {
            Failure::engine(format!(
                "the installed OCR pack could not be loaded: {error}"
            ))
        })
    }

    fn benchmark(&self) -> Result<()> {
        // An existing measurement table (from this data directory) is the
        // record `Auto` already routes on; re-measuring would spend 6-15 s of
        // CPU and GPU probes per run and change the routing mid-run.
        if !self.engine.provider_measurements().records.is_empty() {
            return Ok(());
        }
        self.engine
            .benchmark_providers()
            .map(|_report| ())
            .map_err(|error| Failure::engine(error.to_string()))
    }
}

/// Engine facade used by the harness.
pub struct EngineAdapter {
    engine: Engine,
    /// Whether the run carries an explicit `RankingConfig` (WP-1.7).
    ranked: bool,
}

impl EngineAdapter {
    /// Open the engine for the configured capabilities.
    pub fn open(data_dir: &Path, config: &RunConfig) -> Result<Self> {
        Self::open_with_events(data_dir, config, Arc::new(NoopEvents))
    }

    /// Open the engine and forward its index events to `events` (perf uses
    /// progress events to confirm that bulk indexing is active).
    pub fn open_with_events(
        data_dir: &Path,
        config: &RunConfig,
        events: Arc<dyn EngineEvents>,
    ) -> Result<Self> {
        let engine_config = EngineConfig {
            data_dir: data_dir.to_path_buf(),
            resource_dir: harness_resource_dir(),
        };
        let engine = if config.semantic {
            // The harness is non-shipping tooling (AGENTS section 3) and a
            // release build of the engine ignores path overrides
            // (SPEC-0013-R22), so the harness passes its documented development
            // inputs explicitly instead of relying on the engine to read them.
            Engine::open_with_provider_paths_for_test(
                engine_config,
                events,
                dev_path("SEEKY_MODEL_DIR"),
                dev_path("SEEKY_ORT_LIB"),
                dev_path("SEEKY_WEBGPU_LIB"),
            )
        } else {
            Engine::open_lexical(engine_config, events)
        }
        .map_err(|error| Failure::engine(error.to_string()))?;
        if config.backend != "auto" {
            let backend = Backend::parse(&config.backend)
                .map_err(|error| Failure::usage(error.to_string()))?;
            engine
                .set_backend(backend)
                .map_err(|error| Failure::engine(error.to_string()))?;
        }
        register_then_measure(&BenchInputs { engine: &engine }, config)?;
        Ok(Self {
            engine,
            ranked: config.ranking.is_some(),
        })
    }

    /// The underlying engine.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Run one evaluation query.
    ///
    /// A run without an explicit `RankingConfig` keeps the frozen as-built
    /// `search_with` path. A run with one drains a progressive session, the
    /// only engine path that reads `RankingConfig` (SPEC-0002 v2; WP-4.3), so
    /// the candidate depths and stage switches the run record names are the
    /// ones that produced the ranking. The final emission is the complete
    /// ordered list, and its `config_hash` must equal the configured digest:
    /// a mismatch fails the run instead of producing a silent comparison.
    pub fn search_for_eval(
        &self,
        request: &SearchRequest,
        options: &SearchOptions,
    ) -> Result<SearchOutcome> {
        if !self.ranked {
            return self
                .engine
                .search_with(request, options)
                .map_err(|error| Failure::engine(error.to_string()));
        }
        let expected = self.engine.ranking_config();
        let session = self
            .engine
            .start_search(
                request,
                &SearchSessionOptions {
                    search: options.clone(),
                    supersession: Supersession::None,
                    stop_after: None,
                },
            )
            .map_err(|error| Failure::engine(error.to_string()))?;
        let mut last = None;
        loop {
            match session.next() {
                SearchPoll::Update(update) => last = Some(update),
                SearchPoll::Timeout => {}
                SearchPoll::Finished(outcome) => match &*outcome {
                    SessionOutcome::Completed { .. } => break,
                    SessionOutcome::Failed { error, .. } => {
                        return Err(Failure::engine(format!("ranked search failed: {error}")));
                    }
                    SessionOutcome::Cancelled { .. } => {
                        return Err(Failure::engine("ranked search was cancelled"));
                    }
                    SessionOutcome::Superseded { .. } => {
                        return Err(Failure::engine("ranked search was superseded"));
                    }
                },
            }
        }
        let update = last.ok_or_else(|| Failure::engine("ranked search produced no emission"))?;
        let digest = expected.config_hash();
        if update.config_hash != digest || update.config_version != expected.version {
            return Err(Failure::engine(
                "ranking config provenance mismatch: the session did not run the configured variant",
            ));
        }
        Ok(SearchOutcome {
            response: update.response,
            depth: update.depth,
            filter: update.filter,
            telemetry: update.telemetry,
        })
    }

    /// Add every corpus root with watching disabled, then index it.
    pub fn index_roots(&self, corpus: &Corpus) -> Result<Vec<String>> {
        // ADR-0024: source code is opt-in. A `code_enabled` corpus must turn
        // the setting on before the fast lane scans its code root; otherwise
        // the run indexes only documents and silently measures nothing.
        self.engine
            .set_code_indexing(corpus.code_enabled)
            .map_err(|error| Failure::engine(error.to_string()))?;
        if !self
            .engine
            .wait_for_class_changes(std::time::Duration::from_secs(600))
        {
            return Err(Failure::engine("the source-code setting did not settle"));
        }
        let mut labels = Vec::with_capacity(corpus.roots.len());
        for (root, label) in corpus.roots.iter().zip(&corpus.root_labels) {
            let added = self
                .engine
                .add_root(root)
                .map_err(|error| Failure::engine(error.to_string()))?;
            // Deterministic benchmark indexing never watches the filesystem.
            self.engine
                .set_root_watching(&added.id, false)
                .map_err(|error| Failure::engine(error.to_string()))?;
            labels.push(label.clone());
        }
        for root in &corpus.roots {
            self.engine
                .index_path(root)
                .map_err(|error| Failure::engine(error.to_string()))?;
        }
        Ok(labels)
    }

    /// Shut the engine down.
    pub fn shutdown(self) -> Result<()> {
        self.engine
            .shutdown()
            .map_err(|error| Failure::engine(error.to_string()))
    }
}

/// True when the directory exists and contains at least one entry.
pub fn is_nonempty(data_dir: &Path) -> Result<bool> {
    match std::fs::read_dir(data_dir) {
        Ok(mut entries) => Ok(entries.next().is_some()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Failure::engine(format!(
            "cannot inspect the data directory: {error}"
        ))),
    }
}

/// Read the sidecar.
pub fn read_sidecar(path: &Path) -> Result<IndexMetadata> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        Failure::engine(format!(
            "INDEX_INCOMPATIBLE: cannot read index metadata: {error}"
        ))
    })?;
    let metadata: IndexMetadata = serde_json::from_str(&text).map_err(|error| {
        Failure::engine(format!(
            "INDEX_INCOMPATIBLE: invalid index metadata: {error}"
        ))
    })?;
    if metadata.schema_version != 1 {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: unsupported index metadata schema",
        ));
    }
    Ok(metadata)
}

/// Write the sidecar atomically.
pub fn write_sidecar(path: &Path, metadata: &IndexMetadata) -> Result<()> {
    let text = serde_json::to_string_pretty(metadata)
        .map_err(|error| Failure::engine(format!("cannot serialize index metadata: {error}")))?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, format!("{text}\n"))
        .map_err(|error| Failure::engine(format!("cannot write index metadata: {error}")))?;
    std::fs::rename(&temporary, path)
        .map_err(|error| Failure::engine(format!("cannot publish index metadata: {error}")))
}

/// Verify that the sidecar matches this corpus, code configuration, config
/// hash, and engine snapshot.
pub fn verify_index(
    engine: &Engine,
    path: &Path,
    corpus: &Corpus,
    corpus_hash: &str,
    code_enabled: bool,
) -> Result<IndexMetadata> {
    let metadata = read_sidecar(path)?;
    let snapshot = engine
        .config_snapshot()
        .map_err(|error| Failure::engine(error.to_string()))?;
    if metadata.corpus_id != corpus.id {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: index metadata names a different corpus",
        ));
    }
    if metadata.corpus_hash != corpus_hash {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: corpus hash differs from the index",
        ));
    }
    if metadata.code_enabled != code_enabled {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: code configuration differs from the index",
        ));
    }
    if metadata.config_hash != snapshot.sha256() {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: semantic configuration differs from the index",
        ));
    }
    Ok(metadata)
}

/// Parse a SPEC-0004 query filter object into an engine filter.
///
/// `root_label` is the corpus-relative label of the engine root used for folder
/// filters; the dataset-relative prefix is converted to be root-relative.
pub fn parse_query_filter(
    value: &serde_json::Value,
    root_id: &str,
    root_label: &str,
) -> Result<MetadataFilter> {
    let object = value
        .as_object()
        .ok_or_else(|| filter_error("filter must be an object"))?;
    let mut filter = MetadataFilter::default();
    for (key, value) in object {
        match key.as_str() {
            "extensions" => {
                let items = value
                    .as_array()
                    .ok_or_else(|| filter_error("filters.extensions must be an array"))?;
                for item in items {
                    let extension = item.as_str().ok_or_else(|| {
                        filter_error("filters.extensions entries must be strings")
                    })?;
                    filter.extensions.push(extension.to_string());
                }
            }
            "modified_after" => {
                let text = value
                    .as_str()
                    .ok_or_else(|| filter_error("filters.modified_after must be a string"))?;
                filter.modified_after_ns = Some(
                    crate::environment::parse_rfc3339_ns(text)
                        .ok_or_else(|| filter_error("filters.modified_after must be RFC 3339"))?,
                );
            }
            "modified_before" => {
                let text = value
                    .as_str()
                    .ok_or_else(|| filter_error("filters.modified_before must be a string"))?;
                filter.modified_before_ns = Some(
                    crate::environment::parse_rfc3339_ns(text)
                        .ok_or_else(|| filter_error("filters.modified_before must be RFC 3339"))?,
                );
            }
            "folder_prefix" => {
                let text = value
                    .as_str()
                    .ok_or_else(|| filter_error("filters.folder_prefix must be a string"))?;
                let mut prefix = text.replace('\\', "/").trim_start_matches('/').to_string();
                if !prefix.ends_with('/') {
                    prefix.push('/');
                }
                let label = root_label.trim_end_matches('/');
                let label_prefix = format!("{label}/");
                let relative = if let Some(rest) = prefix.strip_prefix(&label_prefix) {
                    rest.to_string()
                } else if prefix.trim_end_matches('/') == label {
                    String::new()
                } else {
                    return Err(filter_error(
                        "filters.folder_prefix is outside the configured corpus root",
                    ));
                };
                if relative.is_empty() {
                    return Err(filter_error(
                        "filters.folder_prefix cannot be the root itself",
                    ));
                }
                filter.folder = Some(FolderFilter {
                    root_id: root_id.to_string(),
                    relative_prefix: relative,
                });
            }
            "min_bytes" => {
                filter.min_bytes = Some(
                    value
                        .as_u64()
                        .ok_or_else(|| filter_error("filters.min_bytes must be an integer"))?,
                );
            }
            "max_bytes" => {
                filter.max_bytes = Some(
                    value
                        .as_u64()
                        .ok_or_else(|| filter_error("filters.max_bytes must be an integer"))?,
                );
            }
            other => {
                return Err(filter_error(format!("unsupported filter key {other}")));
            }
        }
    }
    Ok(filter)
}

fn filter_error(message: impl Into<String>) -> Failure {
    Failure::dataset(format!("SCHEMA: {}", message.into()))
}

/// Map an engine hit path to a dataset-relative POSIX path.
///
/// `prefixes` pairs each absolute engine root with its corpus-relative label.
pub fn relative_path(hit_path: &str, prefixes: &[(String, String)]) -> Option<String> {
    let normalized = hit_path.replace('\\', "/");
    for (root, label) in prefixes {
        if let Some(rest) = normalized.strip_prefix(root.as_str())
            && let Some(rest) = rest.strip_prefix('/')
            && !rest.is_empty()
        {
            let label = label.trim_end_matches('/');
            return Some(if label.is_empty() {
                rest.to_string()
            } else {
                format!("{label}/{rest}")
            });
        }
    }
    None
}

/// Resolve an engine hit to a dataset document ID.
pub fn hit_document(
    dataset: &seeky_eval::Dataset,
    hit: &seeky_engine::SearchHit,
    prefixes: &[(String, String)],
) -> Result<String> {
    let relative = relative_path(&hit.path, prefixes).ok_or_else(|| {
        Failure::dataset("DANGLING_REFERENCE: result path is outside the corpus root")
    })?;
    let document = dataset.document_by_path(&relative).ok_or_else(|| {
        Failure::dataset("DANGLING_REFERENCE: result path does not map to a dataset document")
    })?;
    Ok(document.id.clone())
}

/// The harness fails closed only when the depth contract can hide results.
///
/// SPEC-0003 §5.3: a response shorter than the metric cutoff is a real result
/// when the engine was asked for at least that cutoff; the metric is computed
/// over the documents it returned (a capped first stage does not make the
/// response fabricated). A post-filter can hide lower-ranked matches only when
/// the unfiltered response filled the requested depth; a list that was already
/// short cannot have more hits beyond it.
#[must_use]
pub fn depth_is_insufficient(
    depth: &DepthReport,
    filter: Option<&FilterReport>,
    cutoff: usize,
) -> bool {
    // Fail closed on a malformed or clamped request: the engine never saw the
    // depth the metric needs.
    if depth.requested_hits < cutoff {
        return true;
    }
    if let Some(report) = filter
        && report.mode == seeky_engine::FilterMode::Post
        && depth.returned_hits >= depth.requested_hits
        && report.returned < cutoff
    {
        return true;
    }
    false
}

/// Aggregate filter mode over the run.
#[must_use]
pub fn aggregate_filter_mode(saw_filter: bool, saw_post: bool) -> &'static str {
    if !saw_filter {
        "none"
    } else if saw_post {
        "post"
    } else {
        "pushdown"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records the registration order of [`register_then_measure`].
    #[derive(Default)]
    struct RecordingInputs {
        steps: std::sync::Mutex<Vec<&'static str>>,
    }

    impl RecordingInputs {
        fn steps(&self) -> Vec<&'static str> {
            self.steps.lock().expect("steps").clone()
        }

        fn push(&self, step: &'static str) {
            self.steps.lock().expect("steps").push(step);
        }
    }

    impl MeasurementInputs for RecordingInputs {
        fn apply_ranking(&self, _document: &str) -> Result<()> {
            self.push("ranking");
            Ok(())
        }

        fn register_reranker_pack(&self, _dir: Option<PathBuf>) {
            self.push("reranker");
        }

        fn register_ocr_pack(&self, _dir: Option<PathBuf>) -> Result<()> {
            self.push("ocr");
            Ok(())
        }

        fn benchmark(&self) -> Result<()> {
            self.push("benchmark");
            Ok(())
        }
    }

    fn auto_config(measured_auto: bool, ranking: Option<&str>) -> RunConfig {
        RunConfig {
            name: "measured-auto".to_string(),
            backend: "auto".to_string(),
            semantic: true,
            measured_auto,
            ranking: ranking.map(str::to_string),
        }
    }

    #[test]
    fn measured_auto_registers_reranker_and_ocr_before_benchmark() {
        // SPEC-0012-R4, R5; SPEC-0003-R25: the speed check reads the ranking
        // configuration, the reranker pack, and the OCR pack from the engine, so
        // every registration precedes it. The regression was the opposite order,
        // which measured and then routed an engine without either pack. The
        // reranker is registered again after the measurement, which releases the
        // resident one: the timed searches must find it resident (S6.4).
        let inputs = RecordingInputs::default();
        register_then_measure(&inputs, &auto_config(true, Some("{}"))).expect("sequence");
        assert_eq!(
            inputs.steps(),
            ["ranking", "reranker", "ocr", "benchmark", "reranker"]
        );

        // Without a ranking document the other registrations still precede it.
        let inputs = RecordingInputs::default();
        register_then_measure(&inputs, &auto_config(true, None)).expect("sequence");
        assert_eq!(inputs.steps(), ["reranker", "ocr", "benchmark", "reranker"]);

        // A run that did not ask for a measured Auto never measures, and never
        // pays the second registration either.
        let inputs = RecordingInputs::default();
        register_then_measure(&inputs, &auto_config(false, None)).expect("sequence");
        assert_eq!(inputs.steps(), ["reranker", "ocr"]);
    }

    #[test]
    fn relative_path_strips_the_root_prefix() {
        // SPEC-0003-R18
        let prefixes = vec![(
            "//?/C:/corpus/data/files".to_string(),
            "data/files".to_string(),
        )];
        assert_eq!(
            relative_path(r"\\?\C:\corpus\data\files\sub\a.txt", &prefixes).as_deref(),
            Some("data/files/sub/a.txt")
        );
        assert_eq!(relative_path("//?/C:/other/a.txt", &prefixes), None);
        assert_eq!(relative_path("//?/C:/corpus/data/files", &prefixes), None);
    }

    #[test]
    fn depth_is_insufficient_fails_closed() {
        // SPEC-0003-R18, R32, §5.3
        let mut depth = DepthReport {
            requested_hits: 100,
            returned_hits: 20,
            distinct_documents: 20,
            candidate_depths: seeky_engine::CandidateDepths::default(),
            candidate_cap_reached: false,
        };
        // A short list from a request at the cutoff is a real result.
        assert!(!depth_is_insufficient(&depth, None, 100));
        // A first-stage cap alone does not make the response truncated.
        depth.candidate_cap_reached = true;
        assert!(!depth_is_insufficient(&depth, None, 100));
        // A clamped request below the cutoff cannot satisfy the metric.
        depth.requested_hits = 50;
        assert!(depth_is_insufficient(&depth, None, 100));
        depth.requested_hits = 100;
        // A post-filter that starves a full-depth list hides matches.
        let post = FilterReport {
            mode: seeky_engine::FilterMode::Post,
            applications: Vec::new(),
            examined: 100,
            matched: 5,
            returned: 5,
            possibly_incomplete: true,
        };
        assert!(!depth_is_insufficient(&depth, Some(&post), 100));
        depth.returned_hits = 100;
        assert!(depth_is_insufficient(&depth, Some(&post), 100));
        assert!(!depth_is_insufficient(&depth, Some(&post), 5));
        // A pushdown filter returns a real short list.
        let pushdown = FilterReport {
            mode: seeky_engine::FilterMode::Pushdown,
            ..post
        };
        assert!(!depth_is_insufficient(&depth, Some(&pushdown), 100));
    }

    #[test]
    fn query_filter_parser_rejects_unknown_keys() {
        // SPEC-0003-R32
        let value = serde_json::json!({"min_size": 10});
        assert!(parse_query_filter(&value, "root", "data/files").is_err());
        let value = serde_json::json!({"modified_after": "not-a-date"});
        assert!(parse_query_filter(&value, "root", "data/files").is_err());
        let value = serde_json::json!({"folder_prefix": "data/files/sub"});
        let filter = parse_query_filter(&value, "root", "data/files").expect("valid filter");
        assert_eq!(filter.folder.expect("folder").relative_prefix, "sub/");
    }
}
