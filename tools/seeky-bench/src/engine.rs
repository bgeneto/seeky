//! Engine adapter, index lifecycle, the one place that searches (SPEC-0003
//! R41), and the index metadata sidecar (R17).

use crate::corpus::Corpus;
use crate::environment::{self, EvaluationSettings, RunConfig};
use crate::{Failure, Result, ranking};
use seeky_engine::indexing::{FileClass, OcrFailure, OcrFileOutcome, class_of_ext};
use seeky_engine::{
    Backend, ComponentRole, ComponentStatus, DegradeReason, DepthReport, DerivedSet, Engine,
    EngineConfig, EngineEvents, FilterReport, FolderFilter, IndexHealth, IndexProgress,
    IndexerEvent, MetadataFilter, RankingConfig, RankingEvent, Root, ScoreMeasurement,
    SearchOptions, SearchOutcome, SearchPoll, SearchRequest, SearchSessionOptions, SearchUpdate,
    SessionOutcome,
};
use seeky_eval::{
    DerivedSetInfo, IndexReaders, ModelInfo, PipelineInfo, RankingOrigin, SystemInfo,
};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Sidecar filename inside the data directory.
pub const SIDECAR_NAME: &str = "index.metadata.json";
/// Version of the sidecar. 2 added what the index has read.
pub(crate) const SIDECAR_SCHEMA: u32 = 2;
/// How long a run waits until the derived sets of its index are current.
const DERIVED_SETS_LIMIT: Duration = Duration::from_secs(600);
/// Starts the refusal of a run in which an index did not answer. The commands on
/// a private index show these words, which name no file.
pub(crate) const INDEX_UNANSWERED: &str = "INDEX_UNANSWERED";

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
    /// SHA-256 of the configuration that made the index, without the ranking.
    pub config_hash: String,
    /// Active model hashes.
    pub models: Vec<environment::SnapshotModel>,
    /// Counts.
    pub counts: IndexCounts,
    /// Timings.
    pub timings: IndexTimings,
    /// Corpus-relative root labels.
    pub roots: Vec<String>,
    /// What the index could read besides plain documents.
    pub readers: IndexReaders,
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
    /// Give the engine the ranking of the run.
    fn apply_ranking(&self, ranking: &RankingConfig) -> Result<()>;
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
    if let Some(ranking) = &config.ranking {
        inputs.apply_ranking(ranking)?;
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
    fn apply_ranking(&self, ranking: &RankingConfig) -> Result<()> {
        self.engine
            .set_ranking_config(ranking.clone())
            .map_err(|error| Failure::usage(format!("invalid --config ranking: {error}")))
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
    /// Hash of the ranking of this run, which every list has to name.
    ranking: String,
}

/// What a run measures.
#[derive(Clone, Debug)]
pub struct MeasuredSystem {
    /// Canonical configuration of the engine (`config.snapshot.json`).
    pub snapshot_json: String,
    /// The `system` of the record.
    pub info: SystemInfo,
}

impl EngineAdapter {
    /// Open the engine for the configured capabilities.
    pub fn open(data_dir: &Path, config: &RunConfig) -> Result<Self> {
        Self::open_choosing_pdf(data_dir, config, false)
    }

    /// The same, but without a PDF reader when the run asked for that.
    pub(crate) fn open_choosing_pdf(
        data_dir: &Path,
        config: &RunConfig,
        without_pdf: bool,
    ) -> Result<Self> {
        Self::open_with_events(data_dir, config, Arc::new(NoopEvents), without_pdf)
    }

    /// Open the engine and forward its index events to `events` (perf uses
    /// progress events to confirm that bulk indexing is active).
    pub fn open_with_events(
        data_dir: &Path,
        config: &RunConfig,
        events: Arc<dyn EngineEvents>,
        without_pdf: bool,
    ) -> Result<Self> {
        let engine_config = engine_config(data_dir);
        let engine = if config.semantic {
            // The harness is non-shipping tooling (AGENTS section 3) and a
            // release build of the engine ignores path overrides
            // (SPEC-0013-R22), so the harness passes its documented development
            // inputs explicitly instead of relying on the engine to read them.
            let open = if without_pdf {
                Engine::open_with_provider_paths_without_pdf_for_test
            } else {
                Engine::open_with_provider_paths_for_test
            };
            open(
                engine_config,
                events,
                dev_path("SEEKY_MODEL_DIR"),
                dev_path("SEEKY_ORT_LIB"),
                dev_path("SEEKY_WEBGPU_LIB"),
            )
        } else if without_pdf {
            Engine::open_lexical(engine_config, events)
        } else {
            Engine::open_without_model(engine_config, events)
        }
        .map_err(|error| Failure::engine(error.to_string()))?;
        let ranking = configure(&engine, config)?;
        Ok(Self { engine, ranking })
    }

    /// The engine of the copy of a private index, which
    /// [`crate::private_index::ScratchIndex`] owns: it searches, and starts no
    /// background work (SPEC-0003-R48). When the settings that are saved in the
    /// index rerank, the reranker has no time limit (R42).
    pub(crate) fn open_for_measurement(data_dir: &Path, config: &RunConfig) -> Result<Self> {
        let engine_config = engine_config(data_dir);
        let events = Arc::new(NoopEvents);
        let engine = if config.semantic {
            Engine::open_for_measurement(
                engine_config,
                events,
                dev_path("SEEKY_MODEL_DIR"),
                dev_path("SEEKY_ORT_LIB"),
                dev_path("SEEKY_WEBGPU_LIB"),
            )
        } else {
            Engine::open_for_measurement_without_model(engine_config, events)
        }
        .map_err(engine_failure)?;
        let configured = configure(&engine, config).and_then(|ranking| {
            if config.ranking.is_some() {
                return Ok(ranking);
            }
            let saved = ranking::without_time_limit(engine.ranking_config());
            BenchInputs { engine: &engine }.apply_ranking(&saved)?;
            Ok(saved.sha256())
        });
        match configured {
            Ok(ranking) => Ok(Self { engine, ranking }),
            Err(failure) => {
                // The files of the copy have to be closed before it is deleted.
                let _ = engine.shutdown_and_wait();
                Err(failure)
            }
        }
    }

    /// The underlying engine.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// What an index that this run makes could read besides plain documents,
    /// without what only the run knows: whether it indexes pictures.
    pub fn readers(&self) -> IndexReaders {
        IndexReaders {
            pdf: self.engine.reads_pdf_text(),
            ocr: recognizes_text(&self.engine),
            images: false,
            recognizer: None,
        }
    }

    /// Search as the application does, and give each list to `each` as it
    /// arrives. No other place of the harness searches (SPEC-0003-R41).
    ///
    /// # Errors
    ///
    /// A search that fails or stops, a list of another ranking than that of the
    /// run, a list that lacks an index, and an error of `each`.
    pub fn run_session(
        &self,
        request: &SearchRequest,
        options: &SearchSessionOptions,
        mut each: impl FnMut(Box<SearchUpdate>) -> Result<()>,
    ) -> Result<()> {
        let session = self
            .engine
            .start_search(request, options)
            .map_err(engine_failure)?;
        loop {
            match session.next() {
                SearchPoll::Update(update) => {
                    if update.config_hash != self.ranking {
                        return Err(Failure::engine(
                            "a list does not have the ranking of the run",
                        ));
                    }
                    refuse_unanswered(&update.events)?;
                    each(update)?;
                }
                SearchPoll::Timeout => {}
                SearchPoll::Finished(outcome) => {
                    return match &*outcome {
                        SessionOutcome::Completed { .. } => Ok(()),
                        SessionOutcome::Failed { error, .. } => {
                            Err(Failure::engine(format!("the search failed: {error}")))
                        }
                        SessionOutcome::Cancelled { .. } => {
                            Err(Failure::engine("the search was cancelled"))
                        }
                        SessionOutcome::Superseded { .. } => {
                            Err(Failure::engine("another search took the place of this one"))
                        }
                    };
                }
            }
        }
    }

    /// The last list of a search, which is the complete one.
    pub fn final_list(
        &self,
        request: &SearchRequest,
        options: SearchOptions,
    ) -> Result<SearchOutcome> {
        let options = SearchSessionOptions {
            search: options,
            ..SearchSessionOptions::default()
        };
        let mut last = None;
        self.run_session(request, &options, |update| {
            last = Some(update);
            Ok(())
        })?;
        let update = last.ok_or_else(|| Failure::engine("the search gave no list"))?;
        Ok(SearchOutcome {
            response: update.response,
            depth: update.depth,
            filter: update.filter,
            telemetry: update.telemetry,
        })
    }

    /// The blocking pass of the application, which also keeps what the score
    /// of its list is made of, with and without the limits of the full text.
    ///
    /// # Errors
    ///
    /// A search that fails, or a list of another ranking than that of the run.
    pub fn score_inputs(
        &self,
        request: &SearchRequest,
        options: &SearchOptions,
    ) -> Result<(SearchOutcome, [ScoreMeasurement; 2])> {
        let (ranked, measured) = self
            .engine
            .search_score_inputs(request, options)
            .map_err(engine_failure)?;
        if ranked.ranking.config_hash != self.ranking {
            return Err(Failure::engine(
                "a list does not have the ranking of the run",
            ));
        }
        Ok((ranked.outcome, measured))
    }

    /// Wait until each derived set is the one that this build makes of the
    /// index as it is, because another one gives another order (SPEC-0003-R43).
    ///
    /// # Errors
    ///
    /// `DERIVED_SET_STALE` when that does not happen in ten minutes.
    pub fn wait_for_derived_sets(&self) -> Result<()> {
        if self
            .engine
            .wait_for_derived_sets(DERIVED_SETS_LIMIT)
            .map_err(engine_failure)?
        {
            return Ok(());
        }
        Err(stale_sets(&self.derived_sets()?))
    }

    fn derived_sets(&self) -> Result<Vec<DerivedSet>> {
        self.engine.derived_sets().map_err(engine_failure)
    }

    /// The system that a run measures, as its record names it (SPEC-0003-R43).
    /// `settings` are those of an evaluation, and `readers` those of the index
    /// that the run searches. A run asks for it before its first query, because
    /// it waits for the derived sets.
    ///
    /// # Errors
    ///
    /// `DERIVED_SET_STALE`, and a ranking that asks for a reranker that no
    /// search would run.
    pub fn measured_system(
        &self,
        config: &RunConfig,
        settings: Option<&EvaluationSettings>,
        readers: IndexReaders,
    ) -> Result<MeasuredSystem> {
        self.wait_for_derived_sets()?;
        let applied = self.engine.ranking_config();
        if applied.rerank.enabled && !self.reranker_is_active() {
            return Err(Failure::usage(
                "the ranking has `rerank.enabled`, but no reranker is loaded: name its pack in \
                 SEEKY_RERANK_DIR",
            ));
        }
        let mut derived_sets: Vec<_> = self
            .derived_sets()?
            .into_iter()
            .map(|set| DerivedSetInfo {
                name: set.name.to_string(),
                version: set.version,
            })
            .collect();
        derived_sets.sort_by(|left, right| left.name.cmp(&right.name));
        let snapshot_json = self
            .engine
            .config_snapshot()
            .map_err(engine_failure)?
            .canonical_json();
        let combined = environment::combined_config(
            &snapshot_json,
            config,
            settings,
            &derived_sets,
            &readers,
        )?;
        let config_hash = combined.sha256();
        let ranking_config = ranking::document(&applied);
        let changed = ranking::changed(&ranking_config);
        let info = SystemInfo {
            system_id: config_hash.chars().take(8).collect(),
            config_hash,
            models: environment::snapshot_models(&snapshot_json)
                .into_iter()
                .map(|model| ModelInfo {
                    id: model.id,
                    task: model.task,
                    variant: model.variant,
                    sha256: model.sha256,
                    provider: model.provider,
                })
                .collect(),
            provider: environment::snapshot_provider(&snapshot_json),
            pipeline: Some(PipelineInfo {
                name: environment::PIPELINE_NAME.to_string(),
                version: seeky_engine::PIPELINE_VERSION,
                ranking: if changed.is_empty() {
                    RankingOrigin::Shipped
                } else {
                    RankingOrigin::Variant
                },
                changed,
                ranking_version: applied.version,
                ranking_sha256: applied.sha256(),
                ranking_config,
                base_config_hash: combined.base_sha256(),
                derived_sets,
                readers,
            }),
        };
        Ok(MeasuredSystem {
            snapshot_json,
            info,
        })
    }

    fn reranker_is_active(&self) -> bool {
        self.engine.component_routing().iter().any(|entry| {
            entry.role == ComponentRole::Reranking && entry.status == ComponentStatus::Active
        })
    }

    /// Add every corpus root with watching disabled, then index it. With
    /// `images`, the picture files are indexed too; without it the setting of
    /// the index is left as it is, which in a new index is off.
    ///
    /// # Errors
    ///
    /// Besides the failures of the engine: `PICTURES_NOT_READ` when the model
    /// that reads the text in images could not be loaded, so that an index
    /// with pictures does not hold their text.
    pub fn index_roots(&self, corpus: &Corpus, images: bool) -> Result<Vec<String>> {
        // One event for each job says what recognition did with its file.
        let jobs = images.then(|| self.engine.index_control().subscribe());
        self.set_classes(corpus.code_enabled, images)?;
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
        // Every event of the files above is in the channel: a job sends it
        // before `index_path` can return.
        let unread: u64 = jobs
            .iter()
            .flat_map(std::sync::mpsc::Receiver::try_iter)
            .filter_map(|event| match event {
                IndexerEvent::JobFinished { ocr: Some(ocr), .. } => Some(ocr),
                _ => None,
            })
            .filter(|ocr| {
                matches!(
                    ocr.outcome,
                    OcrFileOutcome::Failed {
                        reason: OcrFailure::EngineLoad
                    }
                )
            })
            .map(|ocr| u64::from(ocr.pages_skipped))
            .sum();
        if unread > 0 {
            return Err(Failure::engine(format!(
                "PICTURES_NOT_READ: {unread} pictures were not read (picture files and pages \
                 without text), because the model that reads the text in images could not be \
                 loaded; make the index again in a new data directory"
            )));
        }
        Ok(labels)
    }

    /// The two settings of the application that decide which files it indexes.
    /// Source code is opt-in (ADR-0024): a `code_enabled` corpus must turn it on
    /// before the fast lane scans its code root; otherwise the run indexes only
    /// documents and silently measures nothing.
    pub(crate) fn set_classes(&self, code: bool, images: bool) -> Result<()> {
        self.engine
            .set_code_indexing(code)
            .map_err(engine_failure)?;
        if images {
            self.engine.set_image_ocr(true).map_err(engine_failure)?;
        }
        if self
            .engine
            .wait_for_class_changes(std::time::Duration::from_secs(600))
        {
            return Ok(());
        }
        Err(Failure::engine(
            "the settings for source code and pictures did not settle",
        ))
    }

    /// The roots of the corpus in the open index.
    pub fn corpus_roots(&self, corpus: &Corpus) -> Result<CorpusRoots> {
        let indexed = self
            .engine
            .list_roots()
            .map_err(|error| Failure::engine(error.to_string()))?;
        match_roots(&indexed, corpus)
    }

    /// Shut the engine down, and wait until the folder is free: the next command
    /// opens it, or this one deletes it.
    pub fn shutdown(self) -> Result<()> {
        self.engine
            .shutdown_and_wait()
            .map_err(|error| Failure::engine(error.to_string()))
    }
}

/// Give an open engine the backend and the components of the run, and return
/// the hash of its ranking.
fn configure(engine: &Engine, config: &RunConfig) -> Result<String> {
    if config.backend != "auto" {
        let backend =
            Backend::parse(&config.backend).map_err(|error| Failure::usage(error.to_string()))?;
        engine
            .set_backend(backend)
            .map_err(|error| Failure::engine(error.to_string()))?;
    }
    register_then_measure(&BenchInputs { engine }, config)?;
    Ok(engine.ranking_config().sha256())
}

/// The paths of the engine of a run.
fn engine_config(data_dir: &Path) -> EngineConfig {
    EngineConfig {
        data_dir: data_dir.to_path_buf(),
        resource_dir: harness_resource_dir(),
    }
}

/// Whether the engine can read the text in images: the recognition is in use, or
/// it loads when an image needs it, and so is the text model, in whose lane the
/// recognition runs.
pub(crate) fn recognizes_text(engine: &Engine) -> bool {
    let routing = engine.component_routing();
    [ComponentRole::Ocr, ComponentRole::IndexingEmbedding]
        .iter()
        .all(|role| {
            routing.iter().any(|entry| {
                entry.role == *role
                    && matches!(
                        entry.status,
                        ComponentStatus::Active | ComponentStatus::Ready
                    )
            })
        })
}

/// Whether a run that opens `data_dir` finds a PDF reader, asked before the
/// open so that a refused run creates nothing.
pub(crate) fn finds_pdf_reader(data_dir: &Path) -> Result<bool> {
    let resolved = engine_config(data_dir).resolve().map_err(engine_failure)?;
    Ok(resolved.pdfium_dll.is_some())
}

/// Refuse to make an index of `roots` that would miss the text of their PDF
/// files without a word. Every command that makes an index of a corpus asks
/// here before it indexes.
///
/// # Errors
///
/// `PDF_READER_MISSING` when the roots hold PDF files, the run has no reader,
/// and `--without-pdf` did not ask for that.
pub(crate) fn require_pdf_reader(
    roots: &[PathBuf],
    reads_pdf: bool,
    without_pdf: bool,
) -> Result<()> {
    if reads_pdf || without_pdf {
        return Ok(());
    }
    let files = count_files(roots, |extension| extension.eq_ignore_ascii_case("pdf"))?;
    if files == 0 {
        return Ok(());
    }
    Err(Failure::engine(format!(
        "PDF_READER_MISSING: the corpus has {files} PDF files and this run has no PDF reader; set \
         SEEKY_PDFIUM_DLL to the PDFium library, or pass --without-pdf to index without their text"
    )))
}

/// Refuse to make an index with pictures that nothing would read, before
/// anything is created. `data_dir` is `None` for an index in a new folder,
/// which has no installed pack. `given` says that the caller brings a
/// recognizer.
///
/// # Errors
///
/// `IMAGE_READER_MISSING` when no OCR pack is named or installed, and for a run
/// without a text model, whose engine skips the lane that recognizes text.
pub(crate) fn require_recognizer(
    data_dir: Option<&Path>,
    config: &RunConfig,
    given: bool,
) -> Result<()> {
    let has_pack = dev_path("SEEKY_OCR_DIR").is_some()
        || data_dir.is_some_and(|dir| engine_config(dir).has_installed_recognizer());
    // The text model of a run is always the one that it names.
    let found = given || (has_pack && dev_path("SEEKY_MODEL_DIR").is_some());
    if config.semantic && found {
        return Ok(());
    }
    Err(Failure::engine(
        "IMAGE_READER_MISSING: --with-images needs a model that reads the text in images and this \
         run has none; set SEEKY_OCR_DIR to the directory of an OCR pack and SEEKY_MODEL_DIR to \
         that of the text model, in a run whose configuration has `semantic` true",
    ))
}

/// Say on standard error how many pictures of `roots` an index without them
/// leaves out, when there are any.
pub(crate) fn note_left_out_pictures(roots: &[PathBuf]) -> Result<()> {
    let pictures = count_files(roots, |extension| {
        class_of_ext(&extension.to_ascii_lowercase()) == Some(FileClass::Image)
    })?;
    if pictures > 0 {
        // A note must not stop a run whose standard error is closed.
        let _ = writeln!(
            std::io::stderr(),
            "seeky-bench: {pictures} pictures of the corpus are not in the index; the application \
             leaves them out by default too. Pass --with-images to index their text."
        );
    }
    Ok(())
}

/// The number of files below `roots` whose extension `wanted` accepts.
fn count_files(roots: &[PathBuf], wanted: impl Fn(&str) -> bool) -> Result<usize> {
    let unreadable = |error: std::io::Error| {
        Failure::dataset(format!("cannot list the corpus files: {}", error.kind()))
    };
    let mut folders = roots.to_vec();
    let mut files = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).map_err(unreadable)? {
            let entry = entry.map_err(unreadable)?;
            let path = entry.path();
            if entry.file_type().map_err(unreadable)?.is_dir() {
                folders.push(path);
            } else if path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(&wanted)
            {
                files += 1;
            }
        }
    }
    Ok(files)
}

/// How two readings differ, in words, or `None` when they are equal. `left` and
/// `right` name the side that alone has read something.
pub(crate) fn reader_difference(
    (left, first): (&str, &IndexReaders),
    (right, second): (&str, &IndexReaders),
) -> Option<String> {
    let mut differences: Vec<_> = [
        ("the text of PDFs", first.pdf, second.pdf),
        ("the text of scanned pages", first.ocr, second.ocr),
        ("the pictures", first.images, second.images),
    ]
    .into_iter()
    .filter(|(_, first, second)| first != second)
    .map(|(what, first, _)| format!("{what} only in {}", if first { left } else { right }))
    .collect();
    if first.recognizer != second.recognizer {
        let named = |recognizer: &Option<String>| {
            recognizer
                .as_ref()
                .map_or_else(|| "none".to_string(), |name| format!("`{name}`"))
        };
        differences.push(format!(
            "other recognizers ({} in {left}, {} in {right})",
            named(&first.recognizer),
            named(&second.recognizer)
        ));
    }
    (!differences.is_empty()).then(|| differences.join(", "))
}

/// Refuse to put files into an index, or to time indexing beside it, when this
/// run reads other files than the index has read. The recognizer is not
/// compared: a run names it from what it has read, and the engine cannot name
/// it before that.
pub(crate) fn require_same_readers(index: &IndexReaders, mut run: IndexReaders) -> Result<()> {
    run.recognizer.clone_from(&index.recognizer);
    match reader_difference(("the index", index), ("this run", &run)) {
        None => Ok(()),
        Some(difference) => Err(Failure::engine(format!(
            "INDEX_INCOMPATIBLE: this run reads other files than the index has read: {difference}"
        ))),
    }
}

#[allow(clippy::needless_pass_by_value)] // used as a `map_err` adapter
pub(crate) fn engine_failure(error: seeky_engine::EngineError) -> Failure {
    Failure::engine(error.to_string())
}

/// The failure that names the derived sets that are not current.
fn stale_sets(sets: &[DerivedSet]) -> Failure {
    let stale: Vec<_> = sets
        .iter()
        .filter(|set| !set.current)
        .map(|set| set.name)
        .collect();
    Failure::engine(format!(
        "DERIVED_SET_STALE: not made again for the present index: {}",
        stale.join(", ")
    ))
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
    let invalid = |error: serde_json::Error| {
        Failure::engine(format!(
            "INDEX_INCOMPATIBLE: invalid index metadata: {error}"
        ))
    };
    let value: serde_json::Value = serde_json::from_str(&text).map_err(invalid)?;
    // Before the fields: an older sidecar lacks some of them.
    if value["schema_version"] != SIDECAR_SCHEMA {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: unsupported index metadata schema; make the index again with \
             `seeky-bench index` in an empty data directory",
        ));
    }
    serde_json::from_value(value).map_err(invalid)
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
    if metadata.config_hash != environment::index_config_hash(&snapshot.canonical_json())? {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: semantic configuration differs from the index",
        ));
    }
    Ok(metadata)
}

/// The roots of a corpus, as the index of a run has them.
pub struct CorpusRoots {
    /// The ID of each root and its corpus-relative label.
    pub ids: Vec<(String, String)>,
    /// The path of each root and its label, the longest path first.
    pub prefixes: Vec<(String, String)>,
}

/// Match each root of the corpus with the root of the index at the same path.
/// Positions say nothing: the index lists its roots by path, and the corpus in
/// the order that it declares.
fn match_roots(indexed: &[Root], corpus: &Corpus) -> Result<CorpusRoots> {
    let slashed = |path: &str| path.replace('\\', "/").trim_end_matches('/').to_string();
    let mut roots = CorpusRoots {
        ids: Vec::new(),
        prefixes: Vec::new(),
    };
    for (root, label) in corpus.roots.iter().zip(&corpus.root_labels) {
        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        let prefix = slashed(&canonical.to_string_lossy());
        let found = indexed
            .iter()
            .find(|other| slashed(&other.path) == prefix)
            .ok_or_else(|| {
                Failure::engine(format!(
                    "INDEX_INCOMPATIBLE: the index does not have the corpus root {label}"
                ))
            })?;
        roots.ids.push((found.id.clone(), label.clone()));
        roots.prefixes.push((prefix, label.clone()));
    }
    roots
        .prefixes
        .sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
    Ok(roots)
}

/// Parse a SPEC-0004 query filter object into an engine filter.
///
/// `roots` pairs the ID of each root of the index with its corpus-relative
/// label. A folder filter names a dataset-relative folder: it goes to the root
/// whose label holds it, and is converted to be relative to that root.
pub fn parse_query_filter(
    value: &serde_json::Value,
    roots: &[(String, String)],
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
                let (root_id, relative) = roots
                    .iter()
                    .find_map(|(id, label)| {
                        let below = prefix.strip_prefix(label.trim_end_matches('/'))?;
                        Some((id, below.strip_prefix('/')?))
                    })
                    .ok_or_else(|| {
                        filter_error("filters.folder_prefix is outside the configured corpus root")
                    })?;
                if relative.is_empty() {
                    return Err(filter_error(
                        "filters.folder_prefix cannot be the root itself",
                    ));
                }
                filter.folder = Some(FolderFilter {
                    root_id: root_id.clone(),
                    relative_prefix: relative.to_string(),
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
    path_document(dataset, &hit.path, prefixes)
}

/// Resolve the path of an indexed file to a dataset document ID.
pub(crate) fn path_document(
    dataset: &seeky_eval::Dataset,
    path: &str,
    prefixes: &[(String, String)],
) -> Result<String> {
    let relative = relative_path(path, prefixes).ok_or_else(|| {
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
/// the list was cut before it: the response filled the requested depth, or a
/// first-stage candidate list was full. The engine counts `returned_hits` after
/// its own post-filter, so only the cap tells of the second case (R32).
///
/// The second case fails only a question that declares structured filters
/// (`declared_filter`). A filter typed in the text is part of the search of the
/// application: its short list is what a user gets, the metrics count the
/// missing match, and the record counts the question (`cut_before_filter`).
#[must_use]
pub fn depth_is_insufficient(
    depth: &DepthReport,
    filter: Option<&FilterReport>,
    cutoff: usize,
    declared_filter: bool,
) -> bool {
    // Fail closed on a malformed or clamped request: the engine never saw the
    // depth the metric needs.
    if depth.requested_hits < cutoff {
        return true;
    }
    let Some(report) = filter else {
        return false;
    };
    if report.mode != seeky_engine::FilterMode::Post {
        return false;
    }
    let full_response_starved =
        depth.returned_hits >= depth.requested_hits && report.returned < cutoff;
    let full_candidates_starved =
        declared_filter && depth.candidate_cap_reached && depth.returned_hits < cutoff;
    full_response_starved || full_candidates_starved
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

/// A list that lacks an index does not measure the search, so it ends the run
/// with the reason (SPEC-0010-R77).
fn refuse_unanswered(events: &[RankingEvent]) -> Result<()> {
    let index = events.iter().find_map(|event| match event {
        RankingEvent::Degraded { reason, .. } => match reason {
            DegradeReason::NoLexical => Some("the full text"),
            DegradeReason::NoNames => Some("the index of names"),
            DegradeReason::NoVectors => Some("the vector index"),
            _ => None,
        },
        RankingEvent::Stage(_) => None,
    });
    match index {
        Some(index) => Err(Failure::engine(format!(
            "{INDEX_UNANSWERED}: {index} did not answer a search, so the run gives no numbers"
        ))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_engine::{Emission, RankingStage};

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
        fn apply_ranking(&self, _ranking: &RankingConfig) -> Result<()> {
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

    // SPEC-0010-R77
    #[test]
    fn a_run_in_which_an_index_did_not_answer_fails_with_the_reason() {
        let degraded = |reason| RankingEvent::Degraded {
            emission: Emission::Hybrid,
            stage: RankingStage::Retrieve,
            reason,
        };
        for (reason, index) in [
            (DegradeReason::NoLexical, "the full text"),
            (DegradeReason::NoNames, "the index of names"),
            (DegradeReason::NoVectors, "the vector index"),
        ] {
            let failure = refuse_unanswered(&[degraded(reason)]).expect_err("no numbers");
            assert!(failure.message.contains(index), "{}", failure.message);
            // The commands on a private index hide the words of the engine.
            let shown = crate::private_index::unsaid("a search failed", failure);
            assert!(shown.message.contains(index), "{}", shown.message);
        }
        // Another stage that fails open leaves the list a measure.
        refuse_unanswered(&[degraded(DegradeReason::RerankerError)]).expect("a measure");
    }

    // SPEC-0003-R43
    #[test]
    fn a_stale_derived_set_stops_the_run_by_its_name() {
        let set = |name, current| DerivedSet {
            name,
            version: "1".into(),
            current,
        };
        let failure = stale_sets(&[set("common_terms", false), set("current", true)]);
        assert_eq!(failure.code, 4);
        assert!(failure.message.starts_with("DERIVED_SET_STALE"));
        assert!(failure.message.ends_with(": common_terms"));
    }

    fn auto_config(measured_auto: bool, ranking: Option<RankingConfig>) -> RunConfig {
        RunConfig {
            name: "measured-auto".to_string(),
            backend: "auto".to_string(),
            semantic: true,
            measured_auto,
            ranking,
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
        let ranking = Some(RankingConfig::default());
        register_then_measure(&inputs, &auto_config(true, ranking)).expect("sequence");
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
        assert!(!depth_is_insufficient(&depth, None, 100, false));
        // A first-stage cap alone does not make the response truncated.
        depth.candidate_cap_reached = true;
        assert!(!depth_is_insufficient(&depth, None, 100, false));
        // A clamped request below the cutoff cannot satisfy the metric.
        depth.requested_hits = 50;
        assert!(depth_is_insufficient(&depth, None, 100, false));
        depth.requested_hits = 100;
        // A post-filter after a full candidate list hides matches (R32). It
        // fails a declared filter. A typed one is counted in the record.
        let cut = FilterReport {
            mode: seeky_engine::FilterMode::Post,
            applications: Vec::new(),
            examined: 100,
            matched: 20,
            returned: 20,
            possibly_incomplete: true,
        };
        assert!(depth_is_insufficient(&depth, Some(&cut), 100, true));
        assert!(!depth_is_insufficient(&depth, Some(&cut), 100, false));
        assert!(!depth_is_insufficient(&depth, Some(&cut), 20, true));
        // A post-filter that starves a full-depth list hides matches.
        let post = FilterReport {
            mode: seeky_engine::FilterMode::Post,
            applications: Vec::new(),
            examined: 100,
            matched: 5,
            returned: 5,
            possibly_incomplete: true,
        };
        assert!(!depth_is_insufficient(&depth, Some(&post), 100, false));
        depth.returned_hits = 100;
        assert!(depth_is_insufficient(&depth, Some(&post), 100, false));
        assert!(!depth_is_insufficient(&depth, Some(&post), 5, false));
        // A pushdown filter returns a real short list.
        let pushdown = FilterReport {
            mode: seeky_engine::FilterMode::Pushdown,
            ..post
        };
        assert!(!depth_is_insufficient(&depth, Some(&pushdown), 100, true));
    }

    // SPEC-0003-R48
    #[test]
    fn the_saved_reranker_of_an_index_has_no_time_limit() {
        let folder = tempfile::tempdir().expect("folder");
        let lexical = RunConfig {
            semantic: false,
            ..crate::private_index::application()
        };
        let limit_with = |saved: bool| {
            let index =
                Engine::open_without_model(engine_config(folder.path()), Arc::new(NoopEvents))
                    .expect("index");
            index.set_reranking_enabled(saved).expect("setting");
            index.shutdown().expect("shutdown");
            let copy =
                EngineAdapter::open_for_measurement(folder.path(), &lexical).expect("the copy");
            let ranking = copy.engine().ranking_config();
            assert_eq!(ranking.rerank.enabled, saved);
            // Each list is compared with the hash that the adapter holds.
            assert_eq!(copy.ranking, ranking.sha256());
            copy.shutdown().expect("shutdown");
            ranking.rerank.latency_budget_ms
        };
        assert_eq!(limit_with(true), Some(ranking::NO_TIME_LIMIT_MS));
        assert_eq!(limit_with(false), None);
    }

    #[test]
    fn query_filter_parser_rejects_unknown_keys() {
        // SPEC-0003-R32
        let roots = roots(&[("root", "data/files")]);
        let value = serde_json::json!({"min_size": 10});
        assert!(parse_query_filter(&value, &roots).is_err());
        let value = serde_json::json!({"modified_after": "not-a-date"});
        assert!(parse_query_filter(&value, &roots).is_err());
        let value = serde_json::json!({"folder_prefix": "data/files/sub"});
        let filter = parse_query_filter(&value, &roots).expect("valid filter");
        assert_eq!(filter.folder.expect("folder").relative_prefix, "sub/");
    }

    fn roots(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(id, label)| ((*id).to_string(), (*label).to_string()))
            .collect()
    }

    #[test]
    fn a_folder_goes_to_the_root_that_holds_it() {
        // SPEC-0003-R32
        let mut roots = roots(&[("documents", "files/documents"), ("code", "files/code")]);
        for _order in 0..2 {
            for (declared, root_id, below) in [
                ("files/documents/reports/", "documents", "reports/"),
                ("files/code/tools", "code", "tools/"),
            ] {
                let value = serde_json::json!({ "folder_prefix": declared });
                let filter = parse_query_filter(&value, &roots).expect("a folder of a root");
                let folder = filter.folder.expect("folder");
                assert_eq!(
                    (folder.root_id.as_str(), folder.relative_prefix.as_str()),
                    (root_id, below)
                );
            }
            roots.reverse();
        }
    }

    #[test]
    fn a_folder_outside_every_root_or_a_root_itself_is_an_error() {
        // SPEC-0003-R32. `files/doc` is only the beginning of the name of
        // `files/documents`.
        let roots = roots(&[("doc", "files/doc"), ("code", "files/code")]);
        for (declared, message) in [
            ("files/documents/x", "outside the configured corpus root"),
            ("files/other", "outside the configured corpus root"),
            ("files/code", "cannot be the root itself"),
        ] {
            let value = serde_json::json!({ "folder_prefix": declared });
            let failure = parse_query_filter(&value, &roots).expect_err(declared);
            assert!(failure.message.contains(message), "{}", failure.message);
        }
    }

    #[test]
    fn corpus_roots_are_matched_by_path_and_a_missing_one_is_named_by_its_label() {
        // SPEC-0003-R32
        let folder = tempfile::tempdir().expect("folder");
        let labels = ["files/documents", "files/code"].map(str::to_string);
        let paths = labels.clone().map(|label| folder.path().join(label));
        for path in &paths {
            std::fs::create_dir_all(path).expect("a root");
        }
        let indexed = |id: &str, path: &Path| Root {
            id: id.to_string(),
            path: std::fs::canonicalize(path)
                .expect("canonical")
                .to_string_lossy()
                .into_owned(),
            documents: 0,
            watch_enabled: false,
        };
        let corpus = Corpus {
            id: "two-roots".to_string(),
            kind: crate::corpus::CorpusKind::Sdc,
            root: folder.path().to_path_buf(),
            manifest_path: folder.path().join("manifest.json"),
            roots: paths.to_vec(),
            root_labels: labels.to_vec(),
            code_enabled: true,
            visibility: "public".to_string(),
            judgment_dir: None,
        };

        // As the store lists them: by path.
        let listed = [indexed("2", &paths[1]), indexed("1", &paths[0])];
        let matched = match_roots(&listed, &corpus).expect("both roots");
        assert_eq!(
            matched.ids,
            roots(&[("1", "files/documents"), ("2", "files/code")])
        );

        let failure = match_roots(&listed[..1], &corpus)
            .err()
            .expect("a root is missing");
        assert_eq!(
            failure.message,
            "INDEX_INCOMPATIBLE: the index does not have the corpus root files/documents"
        );
    }
}
