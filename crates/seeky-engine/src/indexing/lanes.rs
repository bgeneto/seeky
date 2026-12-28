//! The two lane executors: the fast lane (no model) and the semantic lane
//! (one file's cache-missing passages per window) (SPEC-0007 §5.3-§5.5,
//! R15-R21, R22-R25).
//!
//! The executors own the data commits: `CommitFile` for the fast lane and
//! `CommitEmbeddings` for the semantic lane, each carrying its job completion
//! when the job is actually complete. They hold no store lock, no read
//! snapshot, and no inference session across a whole job, so a search never
//! waits for them (R18), and they stop at a batch boundary when a query
//! preempts them or their scope is cancelled (R6, R12).

use super::batching::plan_window;
use super::{Control, IndexMetrics, JobExecution, JobKey, LaneExecutor, LaneWork};
use crate::indexing::governor::Governor;
use seeky_core::{
    Coverage, ExtractError, ExtractLimits, ExtractionService, FileSignature, GenerationId,
    IndexJob, JobErrorKind, JobOutcome, JobState, Lane, LaneActivity, OcrFileOutcome,
    PartialReason, TextEmbedder, ThreadQuality,
};
use seeky_extract::USUAL_PAGE_TIME;
use seeky_store::{
    EmbedRequest, EmbeddedUnit, FilePassage, FileRecord, PassageRecord, Store,
    TEXT_INPUT_RECIPE_VERSION, WriteCommand,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// How long a preempted lane parks before it re-checks the query gate.
pub(crate) const LANE_POLL: Duration = Duration::from_millis(20);

/// Cache-missing passages one file may embed in one semantic pass (ADR-0058).
/// The remaining passages keep the job pending and are the next pass's work.
const SEMANTIC_CHUNKS_PER_PASS: usize = 4_000;

/// How much longer a pass of extraction or the drawing of a page may take that
/// starts in the economical place. An efficient core needs more time for the
/// same work, and what misses its limit without a partial result is skipped for
/// good (SPEC-0008-R10, SPEC-0009-R18).
const ECONOMICAL_DEADLINE_FACTOR: u32 = 2;

/// How long the drawing of a page for OCR may take that starts now. The place
/// of the threads decides, as for a pass of extraction (SPEC-0009-R18,
/// ADR-0128).
pub(crate) fn page_time(governor: &Governor) -> Duration {
    if governor.placement().quality == ThreadQuality::Eco {
        USUAL_PAGE_TIME * ECONOMICAL_DEADLINE_FACTOR
    } else {
        USUAL_PAGE_TIME
    }
}

/// Whether a candidate coverage would cover less of an unchanged source than
/// the stored version. A complete candidate is never lower; a partial candidate
/// over a complete stored version always is (ADR-0058 decision 10).
fn coverage_is_lower(candidate: &Coverage, stored: &Coverage) -> bool {
    if candidate.complete {
        return false;
    }
    if stored.complete {
        return true;
    }
    candidate.chars_indexed < stored.chars_indexed || candidate.pages_indexed < stored.pages_indexed
}

/// Keep at most one pass's cache-missing passages; `true` when work remains.
fn budget_semantic_misses(misses: &mut Vec<usize>) -> bool {
    let budgeted = misses.len() > SEMANTIC_CHUNKS_PER_PASS;
    if budgeted {
        misses.truncate(SEMANTIC_CHUNKS_PER_PASS);
    }
    budgeted
}

/// Whether this file gets an OCR step (SPEC-0009-R11, R14, R20, R40).
///
/// The store already answers it, so no second extraction runs: a file whose
/// fast job settled `ImageOnly` has no text layer at all, so every page is a
/// candidate. A file that was recognized before gets the step too when its
/// reading ended `Empty`, when it has no reading job, or, without text of its
/// own, when its reading is done without an error (a renamed file) or found no
/// file under this name (one that got its old name again), so that old text
/// leaves. A waiting reading does not count: the file can be damaged. A file
/// with any text never gets one, so no page ever
/// carries both a text-layer passage and an OCR duplicate of itself, and a
/// damaged or protected file keeps its earlier version (SPEC-0008-R10).
fn ocr_candidate_in(
    snapshot: &seeky_store::ReadSnapshot,
    job: &IndexJob,
) -> Result<bool, seeky_store::StoreError> {
    let fast = snapshot.job_row(
        &job.root_id,
        job.rel_path.as_str(),
        Lane::Fast,
        GenerationId(0),
    )?;
    let needs_no_own_text = match fast.map(|row| (row.state, row.last_error)) {
        Some((_, Some(JobErrorKind::ImageOnly))) => return Ok(true),
        Some((_, Some(JobErrorKind::Empty))) | None => false,
        Some((JobState::Done, None) | (_, Some(JobErrorKind::Vanished))) => true,
        Some(_) => return Ok(false),
    };
    let Some(file) = snapshot.file_id_by_rel_path(&job.root_id, job.rel_path.as_str())? else {
        return Ok(false);
    };
    Ok(snapshot.has_ocr_record(file)? && !(needs_no_own_text && snapshot.has_own_text(file)?))
}

/// Where the file of one job is.
struct JobFile {
    root: PathBuf,
    path: PathBuf,
}

impl JobFile {
    fn of(
        snapshot: &seeky_store::ReadSnapshot,
        job: &IndexJob,
    ) -> Result<Self, seeky_store::StoreError> {
        // Without its folder the file is out of the index for good.
        let gone = seeky_store::StoreError::NotFound(seeky_core::EntityKind::Root);
        let root = snapshot.root_path(&job.root_id)?.ok_or(gone)?;
        let path = super::scheduler::absolute_path(&root, job.rel_path.as_str());
        Ok(Self { root, path })
    }

    /// The file as it is on the disk now, or why a lane cannot read it
    /// (SPEC-0007-R36).
    fn metadata(&self) -> Result<std::fs::Metadata, JobErrorKind> {
        match crate::indexer::local_metadata(&self.root, &self.path) {
            Ok(metadata) if metadata.is_file() => Ok(metadata),
            // A folder has taken its name.
            Ok(_) => Err(JobErrorKind::Vanished),
            Err(error) if crate::indexer::is_gone(&error) => Err(JobErrorKind::Vanished),
            Err(error) => Err(crate::extraction::io_error_kind(error.kind())),
        }
    }
}

/// What the index has of one file.
#[derive(Default)]
struct StoredVersion {
    signature: Option<FileSignature>,
    coverage: Option<Coverage>,
    lossy_replacements: u32,
    recipe: Option<seeky_core::ExtractRecipe>,
    has_passage: bool,
}

impl StoredVersion {
    fn of(
        snapshot: &seeky_store::ReadSnapshot,
        job: &IndexJob,
        path: &Path,
    ) -> Result<Self, seeky_store::StoreError> {
        let mut stored = Self {
            signature: snapshot.document_signature(path)?,
            ..Self::default()
        };
        if let Some(file) = snapshot.file_id_by_rel_path(&job.root_id, job.rel_path.as_str())? {
            stored.coverage = snapshot.file_coverage(file)?;
            stored.lossy_replacements = snapshot.file_lossy_replacements(file)?.unwrap_or(0);
            stored.recipe = snapshot.file_extract_recipe(file)?;
            stored.has_passage = snapshot.file_has_passage(file)?;
        }
        Ok(stored)
    }
}

/// Where the semantic lane gets its embedder (the engine's lazy slot).
pub type EmbedderSource = Arc<dyn Fn() -> Option<Arc<dyn TextEmbedder>> + Send + Sync>;

/// The pipeline's lane executor.
pub struct FileLaneExecutor {
    store: Store,
    embedder: EmbedderSource,
    governor: Arc<Governor>,
    metrics: Arc<IndexMetrics>,
    extraction: Arc<dyn ExtractionService>,
    lexical_only: bool,
    /// WP-2.10 benchmark chunking profile; `None` is the deployed chunker.
    plan: Option<seeky_extract::ChunkPlan>,
    /// Shutdown, query preemption, and cancelled-scope keys (R6, R12, R18).
    control: Control,
    /// The OCR step this lane runs for a file with no text layer
    /// (SPEC-0009-R22, D-0171). `None` when the engine opened without one.
    ocr: Option<Arc<super::OcrLane>>,
    /// Last `(embedder_ptr, GovernorHint)` pushed to `TextEmbedder::apply_governor_hint`
    /// so batch-size and thread hints actually take effect on startup and mode switches.
    last_hint: std::sync::Mutex<Option<(usize, seeky_core::GovernorHint)>>,
    /// Optional process gauge for the loaded-window latch release (ADR-0064).
    memory: Option<Arc<dyn crate::indexing::MemoryGauge>>,
    /// A non-loading view of the cached embedder, for pressure relief.
    loaded_embedder: Option<EmbedderSource>,
    /// Stage 2 relief hook: release an idle cross-encoder reranker (ADR-0071).
    release_reranker: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Idle eviction hook: release the reranker once nothing has needed it for
    /// `RERANKER_IDLE_MS` (SPEC-0007-R59).
    evict_idle_reranker: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Idle hook: release what indexing left in the text model once no job has
    /// needed it for `TEXT_MODEL_IDLE_MS` (SPEC-0007-R68).
    release_indexing_memory: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// When the engine's own idle releases are due, in milliseconds from now.
    engine_releases_in_ms: Option<Arc<dyn Fn() -> Vec<i64> + Send + Sync>>,
    /// Stage 3 relief hook: drop an idle cached embedder slot when no query is
    /// active (ADR-0071).
    release_idle_embedder: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Audited OS memory trim helper invoked in Stages 2 and 3 (overridable in tests).
    trim_memory: Arc<dyn Fn() + Send + Sync>,
}

impl FileLaneExecutor {
    /// An executor over one store.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        store: Store,
        embedder: EmbedderSource,
        governor: Arc<Governor>,
        metrics: Arc<IndexMetrics>,
        extraction: Arc<dyn ExtractionService>,
        lexical_only: bool,
        plan: Option<seeky_extract::ChunkPlan>,
        control: Control,
        ocr: Option<Arc<super::OcrLane>>,
    ) -> Self {
        Self {
            store,
            embedder,
            governor,
            metrics,
            extraction,
            lexical_only,
            plan,
            control,
            ocr,
            last_hint: std::sync::Mutex::new(None),
            memory: None,
            loaded_embedder: None,
            release_reranker: None,
            evict_idle_reranker: None,
            release_indexing_memory: None,
            engine_releases_in_ms: None,
            release_idle_embedder: None,
            trim_memory: Arc::new(crate::extraction::trim_process_memory),
        }
    }

    /// Attach the non-loading embedder view used by `on_memory_pressure`.
    #[must_use]
    pub(crate) fn with_loaded_embedder(mut self, loaded: EmbedderSource) -> Self {
        self.loaded_embedder = Some(loaded);
        self
    }

    /// Attach the Stage 2 idle-reranker release hook (ADR-0071).
    #[must_use]
    pub(crate) fn with_reranker_releaser(
        mut self,
        release: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        self.release_reranker = Some(release);
        self
    }

    /// Attach the idle reranker eviction hook (SPEC-0007-R59).
    ///
    /// Separate from the Stage 2 pressure hook: that one releases a resident
    /// model because memory is short, this one because nothing has needed it
    /// for the idle window.
    #[must_use]
    pub(crate) fn with_idle_reranker_evictor(
        mut self,
        evict: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        self.evict_idle_reranker = Some(evict);
        self
    }

    /// Attach the idle release of the text model's indexing memory
    /// (SPEC-0007-R68).
    #[must_use]
    pub(crate) fn with_indexing_memory_releaser(
        mut self,
        release: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        self.release_indexing_memory = Some(release);
        self
    }

    /// Attach the times of the releases of the two hooks above
    /// (SPEC-0007-R72).
    #[must_use]
    pub(crate) fn with_engine_releases_in_ms(
        mut self,
        releases_in_ms: Arc<dyn Fn() -> Vec<i64> + Send + Sync>,
    ) -> Self {
        self.engine_releases_in_ms = Some(releases_in_ms);
        self
    }

    /// Attach the Stage 3 idle-embedder release hook (ADR-0071).
    #[must_use]
    pub(crate) fn with_idle_embedder_releaser(
        mut self,
        release: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        self.release_idle_embedder = Some(release);
        self
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_memory_trimmer(mut self, trim: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.trim_memory = trim;
        self
    }

    /// Attach the process memory gauge used to clear the pressure cap latch
    /// only after a loaded window completes below the relax threshold.
    #[must_use]
    pub(crate) fn with_memory_gauge(
        mut self,
        memory: Arc<dyn crate::indexing::MemoryGauge>,
    ) -> Self {
        self.memory = Some(memory);
        self
    }

    /// Push `hint` to `embedder` whenever the embedder instance or the active
    /// governor mode changed (SPEC-0007-R2/R3). Applies the soft-band scale and
    /// returns the hint the caller must use for this window (ADR-0064).
    fn sync_embedder_hint(
        &self,
        embedder: &dyn TextEmbedder,
        hint: seeky_core::GovernorHint,
    ) -> seeky_core::GovernorHint {
        let hint = if self.governor.is_crawl_mode() {
            hint
        } else {
            apply_pressure_scale(
                inference_hint(
                    hint,
                    embedder.recommended_indexing_batch(),
                    self.governor.effective_memory_ceiling_bytes(),
                ),
                self.governor.indexing_batch_scale(),
            )
        };
        embedder.set_indexing_arena_shrink(self.governor.should_shrink_arena());
        let ptr = std::ptr::from_ref(embedder).cast::<()>() as usize;
        let needs_update = self
            .last_hint
            .lock()
            .ok()
            .is_none_or(|slot| *slot != Some((ptr, hint)));
        if needs_update
            && embedder.apply_governor_hint(hint).is_ok()
            && let Ok(mut slot) = self.last_hint.lock()
        {
            *slot = Some((ptr, hint));
        }
        hint
    }

    /// Whether the lane must stop at this boundary: shutdown, or a cancelled
    /// scope that still owns the job (SPEC-0007-R12).
    fn interrupted(&self, job: &IndexJob) -> bool {
        self.control.is_stopping() || self.control.is_cancelled(&JobKey::of(job))
    }

    /// Give way to interactive queries (SPEC-0007-R6). Called before a file or a
    /// window, never while holding a store lock or a snapshot.
    fn yield_to_queries(&self, job: &IndexJob) {
        self.control
            .yield_to_queries(LANE_POLL, &|| self.interrupted(job));
    }

    /// Commit the filename-bearing file row of a permanent skip (ADR-0058,
    /// SPEC-0008-R26). The row has no content and no passages; the filename
    /// component reads its title/path, and the job row keeps the typed reason.
    fn commit_empty_skip_row(
        &self,
        job: &IndexJob,
        path: &Path,
        metadata: &std::fs::Metadata,
    ) -> Result<(), seeky_store::StoreError> {
        let _span = tracing::debug_span!("index.fast.commit").entered();
        let mut row = crate::indexer::file_row(path, metadata);
        // SPEC-0007-R62: a skip row carries its format's recipe, so a later
        // bump retries it once and an unchanged recipe does not.
        row.extract_recipe = crate::indexer::format_of(path).and_then(|format| {
            self.extraction
                .recipe_versions(format, &row.ext)
                .map(|versions| seeky_core::ExtractRecipe {
                    format,
                    version: versions.without_text,
                })
        });
        let file = file_record_of(&job.root_id, &row);
        self.store
            .writer()
            .submit(WriteCommand::CommitFileWithCoverage {
                file,
                passages: Vec::new(),
                coverage: Coverage::partial(PartialReason::HardSkip),
                pending_job: Some(job.id),
                jobs_done: Vec::new(),
            })
            .and_then(seeky_store::Pending::wait)
            .map(|_| ())
    }

    fn fast(&self, job: &IndexJob) -> JobExecution {
        if self.interrupted(job) {
            return JobExecution::interrupted();
        }
        self.yield_to_queries(job);
        // A speed test that began meanwhile starts no file (SPEC-0012-R60).
        if self.interrupted(job) || self.control.benchmark_quiesced() {
            return JobExecution::interrupted();
        }
        maybe_abort("fast-commit");
        let known = self.store.read().and_then(|snapshot| {
            let file = JobFile::of(&snapshot, job)?;
            let stored = StoredVersion::of(&snapshot, job, &file.path)?;
            Ok((file, stored))
        });
        let (file, stored) = match known {
            Ok(known) => known,
            Err(error) => return store_failure(&error, job.attempts),
        };
        let metadata = match file.metadata() {
            Ok(metadata) => metadata,
            Err(reason) => return not_indexed(reason, job.attempts),
        };
        let JobFile {
            root: root_path,
            path,
        } = file;
        let StoredVersion {
            signature: committed_sig,
            coverage,
            lossy_replacements,
            recipe: stored_recipe,
            has_passage,
        } = stored;
        let observed = FileSignature::from_metadata(&metadata);
        let same_version = matches!(committed_sig, Some(committed) if committed == observed);
        // SPEC-0007-R62, ADR-0091: a stored stamp older than the build's recipe
        // for this file makes an unchanged file stale. Which version holds
        // depends on whether it has text (SPEC-0008-R38). A legacy row (no
        // stamp) is version 1 of its extension's format.
        let recipe_stale = same_version && {
            let format = stored_recipe
                .map(|recipe| recipe.format)
                .or_else(|| crate::indexer::format_of(&path));
            let stored_version = stored_recipe.map_or(1, |recipe| recipe.version);
            format
                .and_then(|format| {
                    self.extraction
                        .recipe_versions(format, &crate::indexer::extension_of(&path))
                })
                .is_some_and(|versions| versions.is_stale(stored_version, has_passage))
        };
        // The committed signature is the replay guard: nothing to write, and the
        // scheduler records the completion (SPEC-0007-R10, §5.2). A partial
        // coverage row (ADR-0058) or a non-zero `lossy_replacements` count
        // (ADR-0087 encoding backfill) bypasses the replay guard so the file is
        // re-extracted.
        if same_version
            && coverage.as_ref().is_none_or(|coverage| coverage.complete)
            && lossy_replacements == 0
            && !recipe_stale
        {
            return JobExecution::uncommitted(JobOutcome::Done {
                passages: 0,
                embedded: 0,
                cached: 0,
            });
        }
        let mut limits = ExtractLimits::for_format(
            crate::indexer::format_of(&path).unwrap_or(seeky_core::DocumentFormat::PlainText),
        );
        // A stale partial file restarts at offset 0, so one file's passages
        // never mix two recipes (SPEC-0007-R62).
        if same_version
            && !recipe_stale
            && let Some(coverage) = coverage.as_ref().filter(|coverage| !coverage.complete)
        {
            limits.start_char = coverage.next_char.unwrap_or(0);
            limits.start_page = coverage.next_page.unwrap_or(0);
        }
        let resumed = limits.start_char > 0 || limits.start_page > 0;
        if self.governor.placement().quality == ThreadQuality::Eco {
            limits.deadline *= ECONOMICAL_DEADLINE_FACTOR;
        }
        let (cancel, _cancel_guard) = self.control.cancel_token(job);
        let extracted = tracing::info_span!("index.fast.extract").in_scope(|| {
            crate::indexer::prepare_file(
                &path,
                &metadata,
                self.extraction.as_ref(),
                &limits,
                &cancel,
                self.plan.as_ref(),
            )
        });
        self.governor.note_core(Lane::Fast);
        // Publish only against the version the extractor read. A changed
        // file stays pending so the next pass starts at its own beginning. So
        // does a pass that was told to stop, also when somebody asked for the
        // file again since: its text may be cut off (SPEC-0007-R12).
        let still_current =
            crate::indexer::local_metadata(&root_path, &path).is_ok_and(|current| {
                current.is_file() && FileSignature::from_metadata(&current) == observed
            });
        if !still_current || cancel.is_cancelled() || self.interrupted(job) {
            return JobExecution::interrupted();
        }
        let prepared = match extracted {
            Ok(prepared) => prepared,
            // A document with no extractable text keeps its file row and
            // filename entry and is recorded with the typed `Empty`/`ImageOnly`
            // reason, never dropped silently (SPEC-0008-R8). ADR-0058/R26 also
            // keeps a filename entry for a new file whose content is a
            // permanent skip; an existing version is never replaced by a skip
            // (SPEC-0008-R10, R13).
            Err(error) => {
                let reason = error.job_error_kind();
                let empty_or_image_only = matches!(
                    error,
                    crate::indexer::PrepareError::TooShort
                        | crate::indexer::PrepareError::NoChunks
                        | crate::indexer::PrepareError::Extraction(
                            ExtractError::Empty
                                | ExtractError::ImageOnly
                                | ExtractError::OcrUnavailable
                        )
                );
                // A row without text has no version to keep. It is written
                // again, so that its stamp says that this build refused it
                // too (SPEC-0008-R38).
                let permanent_skip = !has_passage
                    && matches!(
                        reason,
                        JobErrorKind::Binary
                            | JobErrorKind::Encrypted
                            | JobErrorKind::TooLarge
                            | JobErrorKind::Corrupt
                            | JobErrorKind::Timeout
                            | JobErrorKind::MemoryLimit
                            | JobErrorKind::Panic
                            | JobErrorKind::Unsupported
                    );
                if !resumed
                    && (empty_or_image_only || permanent_skip)
                    && let Err(store_error) = self.commit_empty_skip_row(job, &path, &metadata)
                {
                    return store_failure(&store_error, job.attempts);
                }
                return not_indexed(reason, job.attempts);
            }
        };
        if same_version
            && !resumed
            && coverage_is_lower(
                &prepared.coverage,
                &coverage.clone().unwrap_or_else(Coverage::complete),
            )
        {
            // Never replace an unchanged file with a lower-coverage pass; the
            // scheduler still records the job as finished (ADR-0058 decision
            // 10). The typed reason is logged, never a path or content.
            tracing::info!(
                reason = prepared
                    .coverage
                    .reason
                    .map_or("unknown", PartialReason::label),
                "kept the stored version; the new pass would cover less"
            );
            return JobExecution::uncommitted(JobOutcome::Done {
                passages: 0,
                embedded: 0,
                cached: 0,
            });
        }
        let passages = passage_records_of(&prepared);
        let count = u32::try_from(passages.len()).unwrap_or(u32::MAX);
        let file = file_record_of(&job.root_id, &prepared);
        // One commit per file or range; the writer batches commands into one
        // transaction bounded by its unit/time budget (SPEC-0006-R8, R16).
        let resumable =
            prepared.coverage.next_char.is_some() || prepared.coverage.next_page.is_some();
        let finished = prepared.coverage.complete || !resumable;
        let jobs_done = if finished {
            vec![job.id]
        } else {
            // A partial pass must leave the job pending for the next range.
            Vec::new()
        };
        let pending_job = (!finished).then_some(job.id);
        let command = if resumed {
            WriteCommand::CommitFileSegment {
                file,
                passages,
                coverage: prepared.coverage.clone(),
                pending_job,
                jobs_done,
            }
        } else {
            WriteCommand::CommitFileWithCoverage {
                file,
                passages,
                coverage: prepared.coverage.clone(),
                pending_job,
                jobs_done,
            }
        };
        let committed = tracing::debug_span!("index.fast.commit").in_scope(|| {
            self.store
                .writer()
                .submit(command)
                .and_then(seeky_store::Pending::wait)
        });
        match committed {
            Ok(_) => {
                let outcome = JobOutcome::Done {
                    passages: count,
                    embedded: 0,
                    cached: 0,
                };
                if finished {
                    JobExecution::committed(outcome)
                } else {
                    // ADR-0058: the passages and coverage are committed, but
                    // the file has another range; the job stays pending.
                    JobExecution::progress_with(outcome)
                }
            }
            Err(error) => store_failure(&error, job.attempts),
        }
    }

    fn semantic(&self, job: &IndexJob) -> JobExecution {
        let batch = self.semantic_batch(job, &std::collections::HashSet::new());
        if let Some(pending) = batch.pending_commit
            && let Err(error) = pending.wait()
        {
            return store_failure(&error, job.attempts);
        }
        batch.head
    }

    fn semantic_batch(
        &self,
        job: &IndexJob,
        skip_ids: &std::collections::HashSet<seeky_core::JobId>,
    ) -> super::BatchExecution {
        if self.lexical_only {
            return super::BatchExecution::single(JobExecution::uncommitted(JobOutcome::Skipped {
                reason: JobErrorKind::ModelUnavailable,
            }));
        }
        if self.interrupted(job) {
            return super::BatchExecution::single(JobExecution::interrupted());
        }
        let ocr = match self.ocr_step(job) {
            Ok(ocr) => ocr,
            Err(execution) => return super::BatchExecution::single(execution),
        };
        let mut batch = self.semantic_windows_batch(job, ocr, skip_ids);
        batch.head = batch.head.with_ocr(ocr);
        batch
    }

    /// Transcribe the next pages of a file without a text layer. `Err` is how
    /// the job ends before it reaches the vectors.
    fn ocr_step(&self, job: &IndexJob) -> Result<Option<seeky_core::OcrJobSummary>, JobExecution> {
        let Some(lane) = &self.ocr else {
            return Ok(None);
        };
        let candidate = self.store.read().and_then(|snapshot| {
            if !ocr_candidate_in(&snapshot, job)? {
                return Ok(None);
            }
            let id = snapshot.file_id_by_rel_path(&job.root_id, job.rel_path.as_str())?;
            let gone = || seeky_store::StoreError::NotFound(seeky_core::EntityKind::File);
            let id = id.ok_or_else(gone)?;
            let row = snapshot.file_signature(id)?.ok_or_else(gone)?;
            Ok(Some((id.0, row, JobFile::of(&snapshot, job)?)))
        });
        let (file_id, row, file) = match candidate {
            Ok(Some(candidate)) => candidate,
            Ok(None) => return Ok(None),
            Err(error) => return Err(store_failure(&error, job.attempts)),
        };
        let metadata = file
            .metadata()
            .map_err(|reason| not_indexed(reason, job.attempts))?;
        let signature = FileSignature::from_metadata(&metadata);
        let store = super::StoreOcrProvenance::new(self.store.clone(), signature, Some(row));
        let (cancel, _guard) = self.control.cancel_token(job);
        let could_read = lane.reading_identity().is_some();
        let ocr = match lane.step(file_id, &file.path, &store, &cancel) {
            super::OcrStep::Deferred => return Err(JobExecution::interrupted()),
            super::OcrStep::Unreadable(kind) => {
                let reason = crate::extraction::io_error_kind(kind);
                return Err(not_indexed(reason, job.attempts));
            }
            super::OcrStep::Stale => return Err(self.outrun(job)),
            super::OcrStep::StoreFailed if super::room::no_room(&self.store, &self.governor) => {
                return Err(JobExecution::interrupted());
            }
            super::OcrStep::StoreFailed => {
                return Err(not_indexed(JobErrorKind::Store, job.attempts));
            }
            super::OcrStep::NotRun => None,
            super::OcrStep::Ran(summary) => Some(summary),
        };
        if self.interrupted(job)
            || self.governor.status().mode == seeky_core::GovernorMode::Paused
            || self.control.benchmark_quiesced()
            // OCR came back during the run. Its search left this file out,
            // because the job had not ended (SPEC-0009-R14, R31).
            || (!could_read && lane.reading_identity().is_some())
        {
            return Err(JobExecution::interrupted().with_ocr(ocr));
        }
        Ok(ocr)
    }

    /// How a run ends whose file changed or went while it was read
    /// (SPEC-0009-R40): a file that is there is read again, without counting an
    /// attempt.
    fn outrun(&self, job: &IndexJob) -> JobExecution {
        let file = self
            .store
            .read()
            .and_then(|snapshot| snapshot.file_id_by_rel_path(&job.root_id, job.rel_path.as_str()));
        match file {
            Ok(Some(_)) => JobExecution::interrupted(),
            Ok(None) => not_indexed(JobErrorKind::Vanished, job.attempts),
            Err(error) => store_failure(&error, job.attempts),
        }
    }

    /// The model for the windows of a job, when it fills the vector space of
    /// the job's generation. `Err` is what becomes of the job without one.
    fn embedder_for(
        &self,
        job: &IndexJob,
        space_key: &str,
        ocr_partial: bool,
        ocr: Option<seeky_core::OcrJobSummary>,
    ) -> Result<Arc<dyn TextEmbedder>, JobExecution> {
        let Some(embedder) = (self.embedder)() else {
            return Err(JobExecution::uncommitted(JobOutcome::Failed {
                reason: JobErrorKind::ModelUnavailable,
                attempts: job.attempts,
            }));
        };
        // A change of model fills a new generation while the old one still has
        // jobs. The vectors of one space never enter the other (SPEC-0006-R32),
        // so what only the model of the old one could compute stays undone.
        if crate::capability::model_space_key(embedder.descriptor()).as_deref() == Some(space_key) {
            return Ok(embedder);
        }
        if ocr_partial {
            // The next pages do not need the model.
            return Err(JobExecution::progress_with(JobOutcome::Done {
                passages: 0,
                embedded: 0,
                cached: 0,
            })
            .with_ocr(ocr));
        }
        Err(JobExecution::uncommitted(JobOutcome::Skipped {
            reason: JobErrorKind::ModelUnavailable,
        })
        .with_ocr(ocr))
    }

    fn semantic_windows_batch(
        &self,
        job: &IndexJob,
        ocr: Option<seeky_core::OcrJobSummary>,
        skip_ids: &std::collections::HashSet<seeky_core::JobId>,
    ) -> super::BatchExecution {
        // Up to the first window.
        let preparing = tracing::debug_span!("index.semantic.prepare").entered();
        let ocr_partial = ocr
            .as_ref()
            .is_some_and(|summary| summary.pages_deferred > 0);
        let (generation, space_key, passages, already_indexed, doc_context) = {
            let snapshot = match self.store.read() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    return super::BatchExecution::single(store_failure(&error, job.attempts));
                }
            };
            // Bind-on-claim: generation `0` means "the active text generation"
            // (SPEC-0007 §4.6, R9).
            let generation = if job.generation.0 == 0 {
                match snapshot.text() {
                    Some(text) => text.generation,
                    None => {
                        return super::BatchExecution::single(JobExecution::uncommitted(
                            JobOutcome::Skipped {
                                reason: JobErrorKind::ModelUnavailable,
                            },
                        ));
                    }
                }
            } else {
                job.generation
            };
            // The generation's own space: the active one answers queries, a
            // `building` one is a background rebuild (SPEC-0007-R21).
            let space_key = match snapshot.generation_space(generation) {
                Ok(Some(info)) if info.live => info.space_key,
                Ok(_) => None,
                Err(error) => {
                    return super::BatchExecution::single(store_failure(&error, job.attempts));
                }
            };
            let Some(space_key) = space_key else {
                return super::BatchExecution::single(JobExecution::uncommitted(
                    JobOutcome::Skipped {
                        reason: JobErrorKind::ModelUnavailable,
                    },
                ));
            };
            let file = match snapshot.file_id_by_rel_path(&job.root_id, job.rel_path.as_str()) {
                Ok(file) => file,
                Err(error) => {
                    return super::BatchExecution::single(store_failure(&error, job.attempts));
                }
            };
            let Some(file) = file else {
                // The fast lane settled the path without a file row (a skip).
                return super::BatchExecution::single(JobExecution::uncommitted(
                    JobOutcome::Skipped {
                        reason: JobErrorKind::Vanished,
                    },
                ));
            };
            let passages = match snapshot.passages_for_file(file) {
                Ok(passages) => passages,
                Err(error) => {
                    return super::BatchExecution::single(store_failure(&error, job.attempts));
                }
            };
            let already_indexed = match snapshot.indexed_passage_ids_for_file(generation, file) {
                Ok(ids) => ids,
                Err(error) => {
                    return super::BatchExecution::single(store_failure(&error, job.attempts));
                }
            };
            let doc_context = match snapshot.file_doc_context(file) {
                Ok(doc_context) => doc_context,
                Err(error) => {
                    return super::BatchExecution::single(store_failure(&error, job.attempts));
                }
            };
            (
                generation,
                space_key,
                passages,
                already_indexed,
                doc_context,
            )
        };
        if passages.is_empty() {
            if ocr_partial {
                return super::BatchExecution::single(
                    JobExecution::progress_with(JobOutcome::Done {
                        passages: 0,
                        embedded: 0,
                        cached: 0,
                    })
                    .with_ocr(ocr),
                );
            }
            let reason = match ocr {
                Some(summary) if summary.outcome == OcrFileOutcome::ImageOnly => {
                    JobErrorKind::ImageOnly
                }
                _ => JobErrorKind::Empty,
            };
            return super::BatchExecution::single(
                JobExecution::uncommitted(JobOutcome::Skipped { reason }).with_ocr(ocr),
            );
        }
        let inputs = semantic_inputs(job.rel_path.as_str(), &passages, doc_context.as_deref());
        // Skip passages that already have a vector entry in this generation so
        // resumed multi-pass files do not re-read `embedding_cache` or rewrite
        // `vector_entries` in O(N^2). A distilled code passage with no signal is
        // intentionally skipped and treated as satisfied (ADR-0075).
        let unindexed_indices: Vec<usize> = passages
            .iter()
            .enumerate()
            .filter_map(|(index, passage)| {
                (inputs[index].is_some() && !already_indexed.contains(&passage.id)).then_some(index)
            })
            .collect();
        let skipped = inputs.iter().filter(|input| input.is_none()).count();
        let already_hits = u32::try_from(
            passages
                .iter()
                .filter(|passage| already_indexed.contains(&passage.id))
                .count(),
        )
        .unwrap_or(u32::MAX);
        let requests: Vec<EmbedRequest> = unindexed_indices
            .iter()
            .map(|&index| EmbedRequest {
                unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(passages[index].id)),
                input: inputs[index]
                    .as_ref()
                    .expect("a semantic candidate has an input")
                    .clone(),
            })
            .collect();
        let lookups = if requests.is_empty() {
            Vec::new()
        } else {
            match self
                .store
                .read()
                .and_then(|snapshot| snapshot.lookup_embeddings(&space_key, &requests))
            {
                Ok(lookups) => lookups,
                Err(error) => {
                    return super::BatchExecution::single(store_failure(&error, job.attempts));
                }
            }
        };
        let mut misses = Vec::new();
        let mut hits = already_hits;
        let mut cached_entries = Vec::with_capacity(unindexed_indices.len());
        for (&index, lookup) in unindexed_indices.iter().zip(lookups.iter()) {
            match lookup {
                seeky_store::CacheLookup::Hit(values) => {
                    hits += 1;
                    cached_entries.push(EmbeddedUnit {
                        unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(
                            passages[index].id,
                        )),
                        parity_group: String::new(),
                        input: inputs[index]
                            .as_ref()
                            .expect("a semantic candidate has an input")
                            .clone(),
                        values: values.as_ref().to_vec(),
                    });
                }
                seeky_store::CacheLookup::Miss => misses.push(index),
            }
        }
        self.metrics
            .hits
            .fetch_add(u64::from(hits), Ordering::Relaxed);
        self.metrics
            .misses
            .fetch_add(misses.len() as u64, Ordering::Relaxed);
        if hits > 0 {
            self.metrics
                .reused
                .fetch_add(u64::from(hits), Ordering::Relaxed);
        }
        let budgeted = budget_semantic_misses(&mut misses);
        if misses.is_empty() {
            let outcome = JobOutcome::Done {
                passages: u32::try_from(passages.len()).unwrap_or(u32::MAX),
                embedded: 0,
                cached: hits,
            };
            if ocr_partial {
                return self.commit_progress(job, generation, cached_entries, outcome, ocr);
            }
            return self.commit_batch_async(
                job,
                generation,
                cached_entries,
                outcome,
                Vec::new(),
                ocr,
            );
        }
        // Read before the model is asked for, so that no change between the two
        // is missed.
        let mut asked_at = self.governor.changes();
        let mut embedder = match self.embedder_for(job, &space_key, ocr_partial, ocr) {
            Ok(embedder) => embedder,
            Err(execution) => return super::BatchExecution::single(execution),
        };
        if !cached_entries.is_empty() {
            let execution = self.commit_vectors(job, generation, cached_entries, None, false);
            if execution.interrupted || (!execution.partial && !execution.completion_committed) {
                return super::BatchExecution::single(execution);
            }
        }
        let mut embedded = 0u32;
        let mut cursor = 0_usize;
        let activity = self.control.activity_guard(Lane::Semantic);
        drop(preparing);
        while cursor < misses.len() {
            if self.interrupted(job) {
                return super::BatchExecution::single(JobExecution::interrupted());
            }
            self.yield_to_queries(job);
            if self.interrupted(job) {
                return super::BatchExecution::single(JobExecution::interrupted());
            }
            // A speed test stops the next embedding window here; the windows
            // already committed stay committed (SPEC-0012-R60).
            if self.control.benchmark_quiesced() {
                return super::BatchExecution::single(JobExecution::interrupted());
            }
            self.governor.place_this_thread();
            // A long file outlives a mode: full speed that began or ended can
            // have moved the sessions of the model (SPEC-0012-R56).
            let changes = self.governor.changes();
            if changes != asked_at {
                asked_at = changes;
                embedder = match self.embedder_for(job, &space_key, ocr_partial, ocr) {
                    Ok(embedder) => embedder,
                    Err(execution) => return super::BatchExecution::single(execution),
                };
            }
            // The provider is asked here, between two windows, where this
            // worker holds no session lock: a status read only copies the
            // answer (SPEC-0007-R76).
            activity.set(Some(LaneWork {
                activity: LaneActivity::Embedding {
                    done: u32::try_from(cursor)
                        .unwrap_or(u32::MAX)
                        .saturating_add(hits)
                        .saturating_add(u32::try_from(skipped).unwrap_or(u32::MAX)),
                    total: u32::try_from(passages.len()).unwrap_or(u32::MAX),
                },
                processor: embedder.indexing_provider().processor(),
            }));
            let hint = self.sync_embedder_hint(embedder.as_ref(), self.governor.hint());
            let max_window = hint.indexing_max_batch_size.max(1);
            let window_texts: Vec<String> = misses[cursor..]
                .iter()
                .take(max_window)
                .map(|index| {
                    inputs[*index]
                        .as_ref()
                        .expect("a semantic miss has an input")
                        .clone()
                })
                .collect();
            let window = plan_window(&window_texts, &hint);
            if window.is_empty() {
                break;
            }
            let slice = &misses[cursor..cursor + window.len()];
            let head_len = slice.len();
            let last = cursor + head_len == misses.len();
            let room = hint.indexing_max_batch_size.saturating_sub(head_len);
            let companions = if last && !budgeted && !ocr_partial && room > 0 {
                let mut combined: Vec<String> = slice
                    .iter()
                    .map(|index| {
                        inputs[*index]
                            .as_ref()
                            .expect("a semantic miss has an input")
                            .clone()
                    })
                    .collect();
                self.collect_companions(
                    job,
                    generation,
                    &space_key,
                    room,
                    &hint,
                    &mut combined,
                    skip_ids,
                )
            } else {
                Vec::new()
            };
            let mut texts: Vec<&str> = slice
                .iter()
                .map(|index| {
                    inputs[*index]
                        .as_ref()
                        .expect("a semantic miss has an input")
                        .as_str()
                })
                .collect();
            for comp in &companions {
                for (_, input) in &comp.miss_units {
                    texts.push(input.as_str());
                }
            }
            let (cancel, _cancel_guard) = self.control.cancel_token(job);
            let mut vectors = match embedder.embed_passages(&texts, &cancel) {
                Ok(vectors) => vectors,
                Err(seeky_core::InferError::Cancelled) => {
                    return super::BatchExecution::single(JobExecution::interrupted());
                }
                Err(_) => {
                    return super::BatchExecution::single(JobExecution::uncommitted(
                        JobOutcome::Failed {
                            reason: JobErrorKind::Inference,
                            attempts: job.attempts,
                        },
                    ));
                }
            };
            self.governor.note_core(Lane::Semantic);
            if vectors.len() != texts.len() {
                return super::BatchExecution::single(JobExecution::uncommitted(
                    JobOutcome::Failed {
                        reason: JobErrorKind::Inference,
                        attempts: job.attempts,
                    },
                ));
            }
            self.metrics
                .embedded
                .fetch_add(texts.len() as u64, Ordering::Relaxed);
            // The window ran with the indexing session loaded; only now may the
            // latched cap scale clear (ADR-0064 / ADR-0071). A cancelled or
            // failed window returns above and leaves the latch set.
            let was_crawl = self.governor.is_crawl_mode();
            if let Some(memory) = &self.memory {
                self.governor
                    .note_indexing_window_completed_snapshot(memory.snapshot());
            }
            let mut rest_vectors = vectors.split_off(head_len).into_iter();
            let mut entries: Vec<EmbeddedUnit> = Vec::with_capacity(
                head_len
                    + companions
                        .iter()
                        .map(|c| c.cached_entries.len() + c.miss_units.len())
                        .sum::<usize>(),
            );
            for (index, vector) in slice.iter().zip(vectors) {
                entries.push(EmbeddedUnit {
                    unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(passages[*index].id)),
                    parity_group: String::new(),
                    input: inputs[*index]
                        .as_ref()
                        .expect("a semantic miss has an input")
                        .clone(),
                    values: vector.values,
                });
            }
            embedded += u32::try_from(head_len).unwrap_or(u32::MAX);
            cursor += head_len;
            if last {
                let mut companion_completions = Vec::with_capacity(companions.len());
                for comp in companions {
                    let comp_embedded = u32::try_from(comp.miss_units.len()).unwrap_or(u32::MAX);
                    let comp_cached = u32::try_from(comp.cached_entries.len()).unwrap_or(u32::MAX);
                    entries.extend(comp.cached_entries);
                    for (passage_id, input) in comp.miss_units {
                        if let Some(vector) = rest_vectors.next() {
                            entries.push(EmbeddedUnit {
                                unit: seeky_core::UnitRef::Passage(passage_id),
                                parity_group: String::new(),
                                input,
                                values: vector.values,
                            });
                        }
                    }
                    companion_completions.push((
                        comp.job,
                        JobOutcome::Done {
                            passages: u32::try_from(comp.passages).unwrap_or(u32::MAX),
                            embedded: comp_embedded,
                            cached: comp_cached,
                        },
                    ));
                }
                let outcome = JobOutcome::Done {
                    passages: u32::try_from(passages.len()).unwrap_or(u32::MAX),
                    embedded,
                    cached: hits,
                };
                if budgeted || ocr_partial {
                    return self.commit_progress(job, generation, entries, outcome, ocr);
                }
                return self.commit_batch_async(
                    job,
                    generation,
                    entries,
                    outcome,
                    companion_completions,
                    ocr,
                );
            }
            let execution = self.commit_vectors(job, generation, entries, None, true);
            if execution.partial && !was_crawl {
                continue;
            }
            return super::BatchExecution::single(execution);
        }
        super::BatchExecution::single(
            JobExecution::uncommitted(JobOutcome::Done {
                passages: u32::try_from(passages.len()).unwrap_or(u32::MAX),
                embedded,
                cached: hits,
            })
            .with_ocr(ocr),
        )
    }

    /// Whole companion semantic jobs whose cache-missing passages fit in `room`
    /// and the current token budget, so they can be embedded and committed in
    /// the same `CommitEmbeddings` transaction as the head job.
    #[allow(clippy::too_many_arguments)]
    fn collect_companions(
        &self,
        job: &IndexJob,
        generation: GenerationId,
        space_key: &str,
        room: usize,
        hint: &seeky_core::GovernorHint,
        combined_texts: &mut Vec<String>,
        skip_ids: &std::collections::HashSet<seeky_core::JobId>,
    ) -> Vec<CompanionJob> {
        let _span = tracing::debug_span!("index.semantic.companions").entered();
        let Ok(snapshot) = self.store.read() else {
            return Vec::new();
        };
        let limit = room
            .saturating_add(skip_ids.len())
            .saturating_add(8)
            .clamp(16, 256);
        let mut candidates = snapshot
            .ready_semantic_companions(Some(generation), job.priority, limit)
            .unwrap_or_default();
        if snapshot.text().map(|text| text.generation) == Some(generation) {
            candidates.extend(
                snapshot
                    .ready_semantic_companions(None, job.priority, limit)
                    .unwrap_or_default(),
            );
        }
        candidates.retain(|(candidate, _)| {
            candidate.id != job.id
                && !skip_ids.contains(&candidate.id)
                && !self.control.is_cancelled(&JobKey::of(candidate))
                && !self.control.class_is_off(candidate.rel_path.as_str())
                && !self
                    .control
                    .leaves_out(&candidate.root_id, candidate.rel_path.as_str())
                && matches!(ocr_candidate_in(&snapshot, candidate), Ok(false))
        });
        candidates.sort_by_key(|(candidate, _)| {
            (candidate.priority, candidate.enqueued_at_ms, candidate.id)
        });
        candidates.dedup_by_key(|(candidate, _)| candidate.id);

        struct PreparedCandidate {
            job: IndexJob,
            total_passages: usize,
            passages: Vec<(seeky_core::PassageId, String)>,
            req_start: usize,
            req_len: usize,
        }
        let mut prepared = Vec::new();
        let mut all_requests: Vec<EmbedRequest> = Vec::new();
        let passage_cap = room.saturating_mul(2).max(16);

        for (candidate, file) in candidates {
            if all_requests.len() >= passage_cap {
                break;
            }
            // What cannot be read now stays in the queue as a job of its own.
            let (Ok(passages), Ok(doc_context)) = (
                snapshot.passages_for_file(file),
                snapshot.file_doc_context(file),
            ) else {
                continue;
            };
            if passages.is_empty() {
                continue;
            }
            let total_passages = passages.len();
            let inputs = semantic_inputs(
                candidate.rel_path.as_str(),
                &passages,
                doc_context.as_deref(),
            );
            let mut pairs = Vec::with_capacity(total_passages);
            for (passage, input) in passages.into_iter().zip(inputs) {
                if let Some(input) = input {
                    pairs.push((seeky_core::PassageId(passage.id), input));
                }
            }
            if pairs.is_empty() || pairs.len() > room {
                continue;
            }
            let req_start = all_requests.len();
            for (pid, input) in &pairs {
                all_requests.push(EmbedRequest {
                    unit: seeky_core::UnitRef::Passage(*pid),
                    input: input.clone(),
                });
            }
            let req_len = pairs.len();
            prepared.push(PreparedCandidate {
                job: candidate,
                total_passages,
                passages: pairs,
                req_start,
                req_len,
            });
        }

        if all_requests.is_empty() {
            return Vec::new();
        }
        let Ok(lookups) = snapshot.lookup_embeddings(space_key, &all_requests) else {
            return Vec::new();
        };

        let mut out = Vec::new();
        let mut used_misses = 0usize;
        for cand in prepared {
            let slice = &lookups[cand.req_start..cand.req_start + cand.req_len];
            let mut cached_entries = Vec::new();
            let mut miss_units = Vec::new();
            for ((pid, input), lookup) in cand.passages.into_iter().zip(slice.iter()) {
                match lookup {
                    seeky_store::CacheLookup::Hit(values) => {
                        cached_entries.push(EmbeddedUnit {
                            unit: seeky_core::UnitRef::Passage(pid),
                            parity_group: String::new(),
                            input,
                            values: values.as_ref().to_vec(),
                        });
                    }
                    seeky_store::CacheLookup::Miss => {
                        miss_units.push((pid, input));
                    }
                }
            }
            if used_misses + miss_units.len() > room {
                continue;
            }
            let prev_len = combined_texts.len();
            for (_, input) in &miss_units {
                combined_texts.push(input.clone());
            }
            if plan_window(combined_texts, hint).len() < combined_texts.len() {
                combined_texts.truncate(prev_len);
                break;
            }
            used_misses += miss_units.len();
            let comp_hits = cached_entries.len() as u64;
            let comp_misses = miss_units.len() as u64;
            self.metrics.hits.fetch_add(comp_hits, Ordering::Relaxed);
            self.metrics
                .misses
                .fetch_add(comp_misses, Ordering::Relaxed);
            if comp_hits > 0 {
                self.metrics.reused.fetch_add(comp_hits, Ordering::Relaxed);
            }
            out.push(CompanionJob {
                job: cand.job,
                passages: cand.total_passages,
                cached_entries,
                miss_units,
            });
            if used_misses >= room {
                break;
            }
        }
        out
    }

    /// Commit one semantic pass without completing the job (ADR-0058/R45).
    /// The next pass sees the remaining cache misses and resumes.
    fn commit_progress(
        &self,
        job: &IndexJob,
        generation: GenerationId,
        entries: Vec<EmbeddedUnit>,
        outcome: JobOutcome,
        ocr: Option<seeky_core::OcrJobSummary>,
    ) -> super::BatchExecution {
        let _span = tracing::debug_span!("index.semantic.commit").entered();
        match self.store.writer().submit(WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done: Vec::new(),
        }) {
            Ok(pending) => super::BatchExecution {
                head: JobExecution::progress_with(outcome).with_ocr(ocr),
                companions: Vec::new(),
                pending_commit: Some(pending),
            },
            Err(error) => super::BatchExecution::single(store_failure(&error, job.attempts)),
        }
    }

    fn commit_batch_async(
        &self,
        job: &IndexJob,
        generation: GenerationId,
        entries: Vec<EmbeddedUnit>,
        outcome: JobOutcome,
        companions: Vec<(IndexJob, JobOutcome)>,
        ocr: Option<seeky_core::OcrJobSummary>,
    ) -> super::BatchExecution {
        let _span = tracing::debug_span!("index.semantic.commit").entered();
        let mut jobs_done = Vec::with_capacity(1 + companions.len());
        jobs_done.push(job.id);
        for (comp, _) in &companions {
            jobs_done.push(comp.id);
        }
        match self.store.writer().submit(WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done,
        }) {
            Ok(pending) => super::BatchExecution {
                head: JobExecution::committed(outcome).with_ocr(ocr),
                companions,
                pending_commit: Some(pending),
            },
            Err(error) => super::BatchExecution::single(store_failure(&error, job.attempts)),
        }
    }

    /// One `CommitEmbeddings` for one window. `outcome` is `Some` only for the
    /// window that completes the file, so a partial window never marks the job
    /// done (SPEC-0007-R17, R37). `abort_partial` arms the R37 fail point for a
    /// partial *embedding* window (the cache-hit materialization does not).
    fn commit_vectors(
        &self,
        job: &IndexJob,
        generation: GenerationId,
        entries: Vec<EmbeddedUnit>,
        outcome: Option<JobOutcome>,
        abort_partial: bool,
    ) -> JobExecution {
        let jobs_done = outcome.as_ref().map(|_| vec![job.id]).unwrap_or_default();
        let submitted = tracing::debug_span!("index.semantic.commit").in_scope(|| {
            self.store.writer().submit(WriteCommand::CommitEmbeddings {
                generation,
                entries,
                jobs_done,
            })
        });
        match submitted.and_then(|pending| {
            tracing::debug_span!("index.commit.wait").in_scope(|| pending.wait())
        }) {
            Ok(_) => match outcome {
                Some(outcome) => JobExecution::committed(outcome),
                None => {
                    // Test-only fail point (SPEC-0007-R37): a kill exactly after
                    // a partial window's commit.
                    if abort_partial {
                        maybe_abort("semantic-window");
                    }
                    JobExecution::progress()
                }
            },
            Err(error) => store_failure(&error, job.attempts),
        }
    }

    /// Input-recipe version this build embeds under.
    #[must_use]
    pub fn input_recipe_version(&self) -> u32 {
        TEXT_INPUT_RECIPE_VERSION
    }
}

/// Apply the provider's micro-batch cap beneath the pipeline window. Scale
/// the cap down for a lower memory ceiling while retaining a single input.
fn inference_hint(
    mut hint: seeky_core::GovernorHint,
    recommendation: Option<(usize, usize)>,
    ceiling: u64,
) -> seeky_core::GovernorHint {
    if let Some((size, tokens)) = recommendation {
        let reference = seeky_core::GovernorCeilings::R3_BUDGET_BYTES;
        let scale = |cap: usize| {
            ((cap as u64).saturating_mul(ceiling.min(reference)) / reference).max(1) as usize
        };
        hint.indexing_max_batch_size = hint.indexing_max_batch_size.min(scale(size));
        hint.indexing_max_batch_tokens = hint.indexing_max_batch_tokens.min(scale(tokens));
    }
    hint
}

/// Apply the soft-band cap scale after the provider recommendation clamp, so
/// the reduced cap is actually below the default micro-batch (ADR-0064).
/// Floors: one passage and 512 padded tokens.
fn apply_pressure_scale(
    mut hint: seeky_core::GovernorHint,
    scale_percent: u8,
) -> seeky_core::GovernorHint {
    if scale_percent >= 100 {
        return hint;
    }
    let scale = u64::from(scale_percent);
    let base_size = hint.indexing_max_batch_size.max(1);
    let base_tokens = hint.indexing_max_batch_tokens.max(1);
    hint.indexing_max_batch_size =
        (((base_size as u64).saturating_mul(scale) / 100).max(1) as usize).min(base_size);
    let token_floor = 512_usize.min(base_tokens);
    hint.indexing_max_batch_tokens = (((base_tokens as u64).saturating_mul(scale) / 100)
        .max(token_floor as u64) as usize)
        .min(base_tokens);
    hint
}

struct CompanionJob {
    job: IndexJob,
    passages: usize,
    cached_entries: Vec<EmbeddedUnit>,
    miss_units: Vec<(seeky_core::PassageId, String)>,
}

impl LaneExecutor for FileLaneExecutor {
    /// An OCR job waits until the store can say from which version of a file a
    /// page was read (SPEC-0006-R80).
    fn must_wait(&self, job: &IndexJob) -> bool {
        job.lane == Lane::Semantic
            && self.ocr.is_some()
            && !self.store.page_versions_known()
            && self
                .store
                .read()
                .and_then(|snapshot| ocr_candidate_in(&snapshot, job))
                .unwrap_or(false)
    }

    fn execute(&self, job: &IndexJob) -> JobExecution {
        let _span = tracing::info_span!(
            "index.job",
            lane = job.lane.as_str(),
            trigger = job.trigger.as_str(),
            attempts = job.attempts,
        )
        .entered();
        match job.lane {
            Lane::Fast => self.fast(job),
            Lane::Semantic => self.semantic(job),
            Lane::Visual => {
                // No visual channel exists yet; the hook reports zero work.
                JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::Unsupported,
                })
            }
        }
    }

    fn execute_batch(
        &self,
        job: &IndexJob,
        skip_ids: &std::collections::HashSet<seeky_core::JobId>,
    ) -> super::BatchExecution {
        let _span = tracing::info_span!(
            "index.job",
            lane = job.lane.as_str(),
            trigger = job.trigger.as_str(),
            attempts = job.attempts,
        )
        .entered();
        match job.lane {
            Lane::Fast => super::BatchExecution::single(self.fast(job)),
            Lane::Semantic => self.semantic_batch(job, skip_ids),
            Lane::Visual => {
                super::BatchExecution::single(JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::Unsupported,
                }))
            }
        }
    }

    fn on_memory_pressure(&self, lane: Lane) {
        self.on_memory_pressure_stage(lane, super::PressureReliefStage::IndexingAndStore);
    }

    fn on_memory_pressure_stage(&self, lane: Lane, stage: super::PressureReliefStage) {
        if lane != Lane::Semantic {
            return;
        }
        match stage {
            super::PressureReliefStage::IndexingAndStore => {
                if let Some(loaded) = &self.loaded_embedder
                    && let Some(embedder) = loaded()
                {
                    embedder.release_indexing_session();
                }
                if let Some(ocr) = &self.ocr {
                    ocr.release_now();
                }
                self.store.relieve_memory_pressure();
            }
            super::PressureReliefStage::RerankerAndTrim => {
                if let Some(release) = &self.release_reranker {
                    let _ = release();
                }
                (self.trim_memory)();
            }
            super::PressureReliefStage::IdleEmbedderAndTrim => {
                if !self.control.query_active() {
                    if let Some(release) = &self.release_idle_embedder {
                        let _ = release();
                    }
                    (self.trim_memory)();
                }
            }
        }
    }

    fn on_idle(&self, lane: Lane) -> bool {
        // The semantic lane is the one that ticks on every idle poll; the fast
        // lane's ticks must not double the check (SPEC-0007-R59).
        if lane != Lane::Semantic {
            return false;
        }
        let mut released = false;
        if let Some(ocr) = &self.ocr {
            released |= ocr.release_if_idle();
        }
        // A query in flight holds its own `Arc` to the model, so eviction would
        // not interrupt it; it would still make the next pair reload a model the
        // user is actively using, so the tick waits for the lane to be free
        // (SPEC-0007-R59, R68).
        if !self.control.query_active() {
            if let Some(evict) = &self.evict_idle_reranker {
                released |= evict();
            }
            if let Some(release) = &self.release_indexing_memory {
                released |= release();
            }
        }
        released
    }

    fn idle_releases_in_ms(&self, lane: Lane) -> Vec<i64> {
        if lane != Lane::Semantic {
            return Vec::new();
        }
        let ocr = self.ocr.as_ref().map(|ocr| ocr.release_in_ms());
        let engine = self
            .engine_releases_in_ms
            .as_ref()
            .map(|releases_in_ms| releases_in_ms());
        ocr.into_iter()
            .chain(engine.into_iter().flatten())
            .collect()
    }
}

/// Test-only process abort at a named lane boundary, mirroring the store's and
/// the reconcile's crash-test fail points (SPEC-0007-R37). Inert unless a test
/// sets `SEEKY_TWO_SPEED_ABORT` in a debug build.
fn maybe_abort(fail_point: &str) {
    let asked = seeky_core::development_variable("SEEKY_TWO_SPEED_ABORT");
    if asked.is_some_and(|asked| asked == fail_point) {
        std::process::abort();
    }
}

/// The embedding preimage: in-document heading path plus passage text, never the
/// file name or the path (SPEC-0007 §5.5, R24).
#[must_use]
pub fn embedding_input(heading_path: Option<&str>, text: &str) -> String {
    match heading_path {
        Some(heading) if !heading.is_empty() => format!("{heading}\n{text}"),
        _ => text.to_string(),
    }
}

/// The embedding preimages of one file's passages for the semantic lane.
///
/// A data file has none (ADR-0116): a job that an older version left for it
/// ends without a call of the model.
///
/// Document files keep the as-built heading path plus text. A `FileClass::Code`
/// file is distilled (ADR-0075): a passage with comments, docstrings, or
/// declarations gets the distilled input, a pure-body passage is omitted
/// (`None`) so no vector is inferred or stored for it, and a file with no
/// distilled passage at all falls back to passage 0 with identifier splitting so
/// it remains semantically reachable. The file name, folder, and extension
/// never enter an input (SPEC-0008-R18).
fn semantic_inputs(
    rel_path: &str,
    passages: &[FilePassage],
    doc_context: Option<&str>,
) -> Vec<Option<String>> {
    if super::ingress::is_data_path(rel_path) {
        return vec![None; passages.len()];
    }
    if super::ingress::class_of_rel_path(rel_path) != Some(super::ingress::FileClass::Code) {
        return passages
            .iter()
            .enumerate()
            .map(|(index, passage)| {
                if index == 0 {
                    let head = seeky_extract::build_denoised_doc_head(
                        &passage.text,
                        seeky_extract::DEFAULT_DOC_HEAD_MAX_CHARS,
                    );
                    let base = if head.is_empty() {
                        passage.text.as_str()
                    } else {
                        head.as_str()
                    };
                    let mut input = embedding_input(passage.heading_path.as_deref(), base);
                    if let Some(ctx) = doc_context.filter(|ctx| !ctx.is_empty()) {
                        input.push('\n');
                        input.push_str(ctx);
                    }
                    Some(input)
                } else {
                    Some(embedding_input(
                        passage.heading_path.as_deref(),
                        &passage.text,
                    ))
                }
            })
            .collect();
    }
    let extension = Path::new(rel_path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let raw_pairs: Vec<(Option<&str>, &str)> = passages
        .iter()
        .map(|passage| (passage.heading_path.as_deref(), passage.text.as_str()))
        .collect();
    let mut inputs = seeky_extract::distill_code_passages(extension, &raw_pairs);
    if inputs.iter().all(Option::is_none)
        && let Some(first) = inputs.first_mut()
    {
        let passage = &passages[0];
        *first = Some(code_fallback_embedding_input(
            passage.heading_path.as_deref(),
            &passage.text,
        ));
    }
    inputs
}

/// Passage-0 fallback for an uncommented code file: identifier-split text with
/// its in-document heading path, never a file name or path (ADR-0075).
fn code_fallback_embedding_input(heading_path: Option<&str>, text: &str) -> String {
    let mut out = String::new();
    if let Some(heading) = heading_path.filter(|heading| !heading.is_empty()) {
        out.push_str(&seeky_extract::split_identifiers(heading));
        out.push('\n');
    }
    out.push_str(&seeky_extract::split_identifiers(text));
    out
}

/// Convenience for the engine: the file record of one prepared file.
#[must_use]
pub fn file_record_of(root_id: &str, prepared: &crate::indexer::PreparedFile) -> FileRecord {
    FileRecord {
        root_id: root_id.to_string(),
        path: prepared.path.clone(),
        title: prepared.title.clone(),
        ext: prepared.ext.clone(),
        size: prepared.size,
        modified: prepared.modified,
        modified_ns: prepared.modified_ns,
        file_key: prepared.file_key.clone(),
        language: prepared.language.clone(),
        doc_context: prepared.doc_context.clone(),
        lossy_replacements: prepared.lossy_replacements,
        extract_recipe: prepared.extract_recipe,
        content: prepared.content.clone(),
    }
}

/// The passages of one prepared file, with the chunker's token estimate
/// (SPEC-0007-R16) and extracted locator (SPEC-0011-R21).
#[must_use]
pub fn passage_records_of(prepared: &crate::indexer::PreparedFile) -> Vec<PassageRecord> {
    prepared
        .chunks
        .iter()
        .enumerate()
        .map(|(ordinal, (text, start, end))| {
            let locator = prepared.chunk_locators.get(ordinal).copied().flatten();
            let page = match locator {
                Some(seeky_core::Locator::Page { page }) => Some(page),
                _ => None,
            };
            PassageRecord {
                ordinal: ordinal as i64,
                text: text.clone(),
                page,
                start: *start as i64,
                end: *end as i64,
                token_len: Some(seeky_extract::estimate_tokens(text)),
                locator,
                heading_path: prepared.chunk_headings.get(ordinal).cloned().flatten(),
            }
        })
        .collect()
}

/// End a job that put nothing into the index. What can pass is a failure, which
/// the scheduler tries again; anything else is a property of the file
/// (SPEC-0007-R10, §5.2).
fn not_indexed(reason: JobErrorKind, attempts: u32) -> JobExecution {
    JobExecution::uncommitted(if reason.is_transient() {
        JobOutcome::Failed { reason, attempts }
    } else {
        JobOutcome::Skipped { reason }
    })
}

/// End a job for which the store did not give or take something. A stale job is
/// a removal that won the race, not a data failure, and a job for which the disk has
/// no room is as it was (SPEC-0007-R33).
fn store_failure(error: &seeky_store::StoreError, attempts: u32) -> JobExecution {
    if error.is_out_of_room() {
        return JobExecution::interrupted();
    }
    let reason = if matches!(error, seeky_store::StoreError::StaleJob) {
        JobErrorKind::Vanished
    } else {
        super::store_error_kind(error)
    };
    not_indexed(reason, attempts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::CancelToken;
    use seeky_core::JobTrigger;
    use seeky_core::{
        ActiveModelDescriptor, GovernorCeilings, GovernorHint, GovernorMode, InferError, Modality,
        ModelRole, Precision, ProviderKind, TaggedVector,
    };
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    mod outcomes;
    mod passes;
    mod processor;

    const EXTRACTION_RANGES: [&str; 4] = [
        "Atlas marks the beginning of this synthetic document for search.",
        "Boreal marks the second range of this synthetic document for search.",
        "Coral marks the third range of this synthetic document for search.",
        "Delta marks the final range of this synthetic document for search.",
    ];

    struct ShortExtractionPasses<F>(F);

    impl<F: Fn() + Send + Sync> ExtractionService for ShortExtractionPasses<F> {
        fn recipe_versions(
            &self,
            _format: seeky_core::DocumentFormat,
            _extension: &str,
        ) -> Option<seeky_core::RecipeVersions> {
            Some(seeky_core::RecipeVersions::same(1))
        }

        fn extract(
            &self,
            _input: &seeky_core::ExtractInput<'_>,
            limits: &ExtractLimits,
            _cancel: &CancelToken,
        ) -> Result<seeky_core::ExtractedDocument, ExtractError> {
            let mut cursor = 0;
            let (range, text) = EXTRACTION_RANGES
                .iter()
                .enumerate()
                .find(|(_, text)| {
                    if cursor == limits.start_char {
                        return true;
                    }
                    cursor += text.len() as u64 + 1;
                    false
                })
                .expect("resume at a range boundary");
            let mut document =
                seeky_core::ExtractedDocument::empty(seeky_core::DocumentFormat::PlainText);
            let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
            document.blocks = vec![seeky_core::Block {
                kind: seeky_core::BlockKind::Paragraph,
                span: seeky_core::TextSpan::new(0, chars),
                locator: None,
                language: None,
            }];
            document.text = (*text).to_string();
            if range + 1 < EXTRACTION_RANGES.len() {
                document.partial.coverage = Coverage::partial(PartialReason::CharBudget);
                document.partial.coverage.next_char = Some(cursor + text.len() as u64 + 1);
            }
            document.partial.coverage.chars_indexed = text.len() as u64;
            (self.0)();
            Ok(document)
        }
    }

    fn with_fast_lane_file(test: impl FnOnce(Store, Control, IndexJob, PathBuf)) {
        with_fast_lane_job("ranges.txt", &EXTRACTION_RANGES.join("\n"), test);
    }

    /// Run `test` with one file and its waiting job.
    fn with_fast_lane_job(
        name: &str,
        content: &str,
        test: impl FnOnce(Store, Control, IndexJob, PathBuf),
    ) {
        let dir = std::env::temp_dir().join(format!(
            "seeky-fast-lane-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let data = dir.join("data");
        let store = Store::open(
            seeky_store::StoreConfig::new(data.clone()),
            Arc::new(seeky_store::VolumeDiskSpace::new(data)),
        )
        .unwrap();
        let path = dir.join(name);
        std::fs::write(&path, content).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: dir.to_string_lossy().into_owned(),
            })
            .unwrap()
            .wait()
            .unwrap();
        let root_id = store.read().unwrap().list_roots().unwrap().remove(0).id;
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
                root_id,
                rel_path: seeky_core::RelPath(name.into()),
                lane: Lane::Fast,
                trigger: seeky_core::JobTrigger::Watcher,
                priority: seeky_core::BAND_WATCHER,
                generation: GenerationId(0),
                enqueued_at_ms: 0,
            }]))
            .unwrap()
            .wait()
            .unwrap();
        let job = store
            .read()
            .unwrap()
            .ready_jobs(Lane::Fast, None, 1)
            .unwrap()
            .remove(0);
        test(store.clone(), Control::new(), job, path);
        store.shutdown().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn fast_lane_for_test(
        store: Store,
        control: Control,
        extraction: Arc<dyn ExtractionService>,
    ) -> FileLaneExecutor {
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        FileLaneExecutor::new(
            store,
            Arc::new(|| None),
            governor,
            Arc::new(IndexMetrics::default()),
            extraction,
            true,
            None,
            control,
            None,
        )
    }

    // SPEC-0007-R6, SPEC-0012-R60: a file that gives way to a search does not
    // start when a speed test takes the lanes meanwhile.
    #[test]
    fn a_speed_test_keeps_a_waiting_file_from_starting() {
        with_fast_lane_file(|store, control, job, _| {
            let reads = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&reads);
            let executor = fast_lane_for_test(
                store.clone(),
                control.clone(),
                Arc::new(ShortExtractionPasses(move || {
                    counted.fetch_add(1, Ordering::SeqCst);
                })),
            );
            // A search parks the lane for as long as the test needs.
            let search = control.query_guard();
            let (interrupted, quiesce) = std::thread::scope(|scope| {
                let waiting = scope.spawn(|| executor.fast(&job).interrupted);
                while control.waits.load(Ordering::SeqCst) == 0 {
                    assert!(!waiting.is_finished(), "started during a search");
                    std::thread::yield_now();
                }
                let quiesce = control.begin_benchmark_quiesce();
                (waiting.join().unwrap(), quiesce)
            });
            assert!(interrupted);
            assert_eq!(reads.load(Ordering::SeqCst), 0, "the file was read");
            let waiting = store.read().unwrap().ready_jobs(Lane::Fast, None, 1);
            let waiting = waiting.unwrap().remove(0);
            assert_eq!((waiting.id, waiting.attempts), (job.id, 0));

            drop(search);
            drop(quiesce);
            let after = executor.fast(&job);
            assert!(!after.interrupted);
            assert!(matches!(
                after.outcome,
                JobOutcome::Done { passages: 1, .. }
            ));
            assert_eq!(reads.load(Ordering::SeqCst), 1);
        });
    }

    // SPEC-0008-R25: the lane must append intermediate and final ranges, with
    // coverage and searchable passages growing together after each commit.
    #[test]
    fn resumed_extraction_keeps_all_committed_passages() {
        with_fast_lane_file(|store, control, job, _| {
            let executor = fast_lane_for_test(
                store.clone(),
                control,
                Arc::new(ShortExtractionPasses(|| {})),
            );
            for committed in 1..=EXTRACTION_RANGES.len() {
                executor.fast(&job);
                let snapshot = store.read().unwrap();
                let file = snapshot
                    .file_id_by_rel_path(&job.root_id, job.rel_path.as_str())
                    .unwrap()
                    .unwrap();
                let passages = snapshot.passages_for_file(file).unwrap();
                let joined = passages
                    .iter()
                    .map(|passage| passage.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                for range in &EXTRACTION_RANGES[..committed] {
                    let marker = range.split_whitespace().next().unwrap();
                    assert!(
                        joined.contains(marker),
                        "committed range {marker:?} is missing after {committed} passes: {joined:?}"
                    );
                }
                assert_eq!(
                    snapshot.file_coverage(file).unwrap().unwrap().complete,
                    committed == EXTRACTION_RANGES.len()
                );
            }
        });
    }

    // SPEC-0007-R42: a committed removal wins over an in-flight partial pass.
    #[test]
    fn removed_path_cannot_be_restored_by_partial_extraction() {
        with_fast_lane_file(|store, control, job, _| {
            let removal_store = store.clone();
            let root_id = job.root_id.clone();
            let rel_path = job.rel_path.0.clone();
            let executor = fast_lane_for_test(
                store.clone(),
                control,
                Arc::new(ShortExtractionPasses(move || {
                    removal_store
                        .writer()
                        .submit(WriteCommand::RemovePath {
                            root_id: root_id.clone(),
                            rel_path: rel_path.clone(),
                        })
                        .unwrap()
                        .wait()
                        .unwrap();
                })),
            );
            executor.fast(&job);
            assert!(
                store
                    .read()
                    .unwrap()
                    .file_id_by_rel_path(&job.root_id, job.rel_path.as_str())
                    .unwrap()
                    .is_none()
            );
        });
    }

    // SPEC-0007-R12: whoever is told to stop returns what it has. That is not the
    // file, also when the file was asked for again since.
    #[test]
    fn a_pass_that_was_told_to_stop_commits_nothing() {
        struct ToldToStop(Control, JobKey);

        impl ExtractionService for ToldToStop {
            fn recipe_versions(
                &self,
                _format: seeky_core::DocumentFormat,
                _extension: &str,
            ) -> Option<seeky_core::RecipeVersions> {
                Some(seeky_core::RecipeVersions::same(1))
            }

            fn extract(
                &self,
                input: &seeky_core::ExtractInput<'_>,
                limits: &ExtractLimits,
                cancel: &CancelToken,
            ) -> Result<seeky_core::ExtractedDocument, ExtractError> {
                self.0.cancel_keys([self.1.clone()]);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                while !cancel.is_cancelled() {
                    assert!(std::time::Instant::now() < deadline, "no signal to stop");
                    std::thread::yield_now();
                }
                self.0.uncancel(&self.1);
                ShortExtractionPasses(|| {}).extract(input, limits, cancel)
            }
        }

        with_fast_lane_file(|store, control, job, _| {
            let extraction = ToldToStop(control.clone(), JobKey::of(&job));
            let executor = fast_lane_for_test(store.clone(), control, Arc::new(extraction));
            assert!(executor.fast(&job).interrupted);
            let file = store
                .read()
                .unwrap()
                .file_id_by_rel_path(&job.root_id, job.rel_path.as_str())
                .unwrap();
            assert_eq!(file, None);
        });
    }

    // SPEC-0007-R16: a pass prepared against the previous file signature
    // cannot publish the old passages after the file changes.
    #[test]
    fn file_changed_during_extraction_stays_pending_without_stale_passages() {
        with_fast_lane_file(|store, control, job, path| {
            let executor = fast_lane_for_test(
                store.clone(),
                control,
                Arc::new(ShortExtractionPasses(move || {
                    std::fs::write(&path, "The document was edited during its extraction.")
                        .unwrap();
                })),
            );
            executor.fast(&job);
            let snapshot = store.read().unwrap();
            assert!(
                snapshot
                    .file_id_by_rel_path(&job.root_id, job.rel_path.as_str())
                    .unwrap()
                    .is_none()
            );
            assert_eq!(snapshot.ready_jobs(Lane::Fast, None, 1).unwrap(), [job]);
        });
    }

    // SPEC-0007-R12: cancellation at the extraction boundary stops the pass
    // before it starts the store transaction.
    #[test]
    fn cancelled_extraction_does_not_commit_a_range() {
        with_fast_lane_file(|store, control, job, _| {
            let cancellation = control.clone();
            let key = JobKey::of(&job);
            let executor = fast_lane_for_test(
                store.clone(),
                control,
                Arc::new(ShortExtractionPasses(move || {
                    cancellation.cancel_keys([key.clone()]);
                })),
            );
            assert!(executor.fast(&job).interrupted);
            let snapshot = store.read().unwrap();
            assert!(
                snapshot
                    .file_id_by_rel_path(&job.root_id, job.rel_path.as_str())
                    .unwrap()
                    .is_none()
            );
            assert_eq!(snapshot.ready_jobs(Lane::Fast, None, 1).unwrap(), [job]);
        });
    }

    // SPEC-0007-R45, ADR-0058: one pass keeps 4,000 cache misses; the rest
    // are the next pass's work, and a small remainder is not budgeted.
    #[test]
    fn semantic_budget_embeds_a_pass_then_resumes() {
        let mut misses: Vec<usize> = (0..4_001).collect();
        assert!(budget_semantic_misses(&mut misses));
        assert_eq!(misses.len(), SEMANTIC_CHUNKS_PER_PASS);
        assert_eq!(*misses.last().expect("last"), 3_999);

        let mut rest: Vec<usize> = (4_000..4_001).collect();
        assert!(!budget_semantic_misses(&mut rest));
        assert_eq!(rest, vec![4_000]);
    }

    /// The text a newer recipe extracts.
    const REEXTRACTED: &str = "Quarterly Revenue grows every quarter across every region, and the         finance team reports the figures in the board memo that this test re-extracts with the         newer recipe of its format.";

    /// A fake extractor at one recipe version that records each pass's
    /// start offset and returns `text` (or a malformed-input error).
    struct RecipeExtraction {
        versions: seeky_core::RecipeVersions,
        text: &'static str,
        malformed: bool,
        starts: Arc<std::sync::Mutex<Vec<u64>>>,
    }

    impl RecipeExtraction {
        fn new(version: u32, text: &'static str) -> Self {
            Self {
                versions: seeky_core::RecipeVersions::same(version),
                text,
                malformed: false,
                starts: Arc::new(std::sync::Mutex::new(Vec::new())),
            }
        }
    }

    impl ExtractionService for RecipeExtraction {
        fn recipe_versions(
            &self,
            _format: seeky_core::DocumentFormat,
            _extension: &str,
        ) -> Option<seeky_core::RecipeVersions> {
            Some(self.versions)
        }

        fn extract(
            &self,
            _input: &seeky_core::ExtractInput<'_>,
            limits: &seeky_core::ExtractLimits,
            _cancel: &seeky_core::CancelToken,
        ) -> Result<seeky_core::ExtractedDocument, seeky_core::ExtractError> {
            self.starts.lock().unwrap().push(limits.start_char);
            if self.malformed {
                return Err(seeky_core::ExtractError::Malformed {
                    format: seeky_core::DocumentFormat::PlainText,
                    stage: seeky_core::ParseStage::Parse,
                });
            }
            let chars = u32::try_from(self.text.chars().count()).unwrap_or(u32::MAX);
            let mut document =
                seeky_core::ExtractedDocument::empty(seeky_core::DocumentFormat::PlainText);
            document.text = self.text.to_string();
            if chars > 0 {
                document.blocks = vec![seeky_core::Block {
                    kind: seeky_core::BlockKind::Paragraph,
                    span: seeky_core::TextSpan::new(0, chars),
                    locator: None,
                    language: None,
                }];
            }
            Ok(document)
        }
    }

    /// A store with one root over a fresh directory.
    fn recipe_store(name: &str) -> (PathBuf, Store, String) {
        recipe_store_on(name, &crate::indexing::fake_volume::Volume::new())
    }

    /// The same on this volume.
    fn recipe_store_on(
        name: &str,
        volume: &crate::indexing::fake_volume::Volume,
    ) -> (PathBuf, Store, String) {
        let dir = std::env::temp_dir().join(format!(
            "seeky-recipe-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open_with(
            seeky_store::StoreConfig::new(dir.join("data")),
            Arc::new(volume.clone()),
            volume.hooks(),
        )
        .unwrap();
        let corpus = dir.join("corpus");
        std::fs::create_dir_all(&corpus).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: corpus.to_string_lossy().to_string(),
            })
            .unwrap()
            .wait()
            .unwrap();
        let root = store.read().unwrap().list_roots().unwrap()[0].id.clone();
        (dir, store, root)
    }

    // SPEC-0008-R10: an efficient core needs longer for the same file, so a pass
    // that starts in the economical place gets twice the time.
    #[test]
    fn the_economical_place_gets_twice_the_time_for_a_file() {
        #[derive(Default)]
        struct Deadlines(Mutex<Vec<std::time::Duration>>);
        impl ExtractionService for Deadlines {
            fn recipe_versions(
                &self,
                _: seeky_core::DocumentFormat,
                _: &str,
            ) -> Option<seeky_core::RecipeVersions> {
                None
            }

            fn extract(
                &self,
                _: &seeky_core::ExtractInput<'_>,
                limits: &seeky_core::ExtractLimits,
                _: &CancelToken,
            ) -> Result<seeky_core::ExtractedDocument, ExtractError> {
                self.0.lock().unwrap().push(limits.deadline);
                Err(ExtractError::Empty)
            }
        }

        let (dir, store, root) = recipe_store("deadline-of-a-mode");
        let deadlines = Arc::new(Deadlines::default());
        let executor = recipe_executor(&store, deadlines.clone());
        for (mode, name) in [
            (GovernorMode::Default, "economical.txt"),
            (GovernorMode::FullSpeed, "fast.txt"),
        ] {
            executor.governor.set_mode(mode).unwrap();
            std::fs::write(dir.join("corpus").join(name), "quarterly figures").unwrap();
            executor.fast(&recipe_job(&store, &root, name));
        }
        let usual =
            seeky_core::ExtractLimits::for_format(seeky_core::DocumentFormat::PlainText).deadline;
        assert_eq!(*deadlines.0.lock().unwrap(), [usual * 2, usual]);
    }

    /// Commit `old.txt` as an earlier pass left it: its real signature, one
    /// passage, `coverage`, and the stamp `stored` (`None`: a legacy row).
    fn commit_indexed(
        store: &Store,
        root: &str,
        dir: &Path,
        stored: Option<u32>,
        coverage: Coverage,
    ) -> PathBuf {
        let path = dir.join("corpus").join("old.txt");
        std::fs::write(&path, "QuarterlyRevenue grows every quarter\n").unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let mut prepared = crate::indexer::file_row(&path, &metadata);
        prepared.content = "QuarterlyRevenue grows every quarter".to_string();
        prepared.extract_recipe = stored.map(|version| seeky_core::ExtractRecipe {
            format: seeky_core::DocumentFormat::PlainText,
            version,
        });
        store
            .writer()
            .submit(WriteCommand::CommitFileWithCoverage {
                file: file_record_of(root, &prepared),
                passages: vec![seeky_store::PassageRecord {
                    ordinal: 0,
                    text: "QuarterlyRevenue grows every quarter".to_string(),
                    page: None,
                    start: 0,
                    end: 36,
                    token_len: None,
                    locator: None,
                    heading_path: None,
                }],
                coverage,
                pending_job: None,
                jobs_done: Vec::new(),
            })
            .unwrap()
            .wait()
            .unwrap();
        path
    }

    fn recipe_executor(store: &Store, extraction: Arc<dyn ExtractionService>) -> FileLaneExecutor {
        let control = Control::new();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        FileLaneExecutor::new(
            store.clone(),
            Arc::new(|| None),
            governor,
            Arc::new(IndexMetrics::default()),
            extraction,
            true,
            None,
            control,
            None,
        )
    }

    /// Enqueue a real pending fast job for `rel_path`, as the scheduler would.
    fn recipe_job(store: &Store, root: &str, rel_path: &str) -> IndexJob {
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
                root_id: root.to_string(),
                rel_path: seeky_core::RelPath(rel_path.into()),
                lane: Lane::Fast,
                generation: GenerationId(0),
                priority: seeky_core::BAND_RECONCILE,
                trigger: seeky_core::JobTrigger::Reconcile,
                enqueued_at_ms: 0,
            }]))
            .unwrap()
            .wait()
            .unwrap();
        store
            .read()
            .unwrap()
            .job_row(root, rel_path, Lane::Fast, GenerationId(0))
            .unwrap()
            .unwrap()
    }

    fn stored_state(store: &Store, root: &str, rel: &str) -> (Vec<String>, Option<u32>) {
        let snapshot = store.read().unwrap();
        let file = snapshot.file_id_by_rel_path(root, rel).unwrap().unwrap();
        let texts = snapshot
            .passages_for_file(file)
            .unwrap()
            .into_iter()
            .map(|passage| passage.text)
            .collect();
        let version = snapshot
            .file_extract_recipe(file)
            .unwrap()
            .map(|recipe| recipe.version);
        (texts, version)
    }

    // SPEC-0007-R62: an unchanged file stamped below the build's recipe is
    // re-extracted and restamped; a legacy row counts as version 1.
    #[test]
    fn stale_recipe_bypasses_the_unchanged_signature_guard() {
        for stored in [Some(1), None] {
            let (dir, store, root) = recipe_store("stale");
            commit_indexed(&store, &root, &dir, stored, Coverage::complete());
            let fake = Arc::new(RecipeExtraction::new(2, REEXTRACTED));
            let executor = recipe_executor(&store, fake.clone());
            let execution = executor.fast(&recipe_job(&store, &root, "old.txt"));
            assert!(
                matches!(execution.outcome, JobOutcome::Done { passages: 1, .. }),
                "{stored:?}: {:?}",
                execution.outcome
            );
            assert_eq!(fake.starts.lock().unwrap().len(), 1, "{stored:?}");
            let (texts, version) = stored_state(&store, &root, "old.txt");
            assert_eq!(texts, vec![REEXTRACTED]);
            assert_eq!(version, Some(2));
            let _ = store.shutdown();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    // SPEC-0007-R10, SPEC-0007-R62: a current stamp, or a legacy row while the
    // recipe is still 1, keeps the replay guard: nothing is extracted.
    #[test]
    fn current_recipe_keeps_the_replay_guard() {
        for (stored, current) in [(Some(2), 2), (None, 1), (Some(3), 2)] {
            let (dir, store, root) = recipe_store("current");
            commit_indexed(&store, &root, &dir, stored, Coverage::complete());
            let fake = Arc::new(RecipeExtraction::new(current, "never read"));
            let executor = recipe_executor(&store, fake.clone());
            let execution = executor.fast(&recipe_job(&store, &root, "old.txt"));
            assert!(matches!(
                execution.outcome,
                JobOutcome::Done { passages: 0, .. }
            ));
            assert!(
                fake.starts.lock().unwrap().is_empty(),
                "{stored:?} at {current}"
            );
            let _ = store.shutdown();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Commit `name` as an earlier pass left a file without text: its real
    /// signature, no passage, complete coverage, and the stamp `stored`.
    fn commit_without_text(store: &Store, root: &str, dir: &Path, name: &str, stored: u32) {
        let path = dir.join("corpus").join(name);
        std::fs::write(&path, "- • …\n").unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let mut row = crate::indexer::file_row(&path, &metadata);
        row.extract_recipe = Some(seeky_core::ExtractRecipe {
            format: seeky_core::DocumentFormat::PlainText,
            version: stored,
        });
        store
            .writer()
            .submit(WriteCommand::CommitFileWithCoverage {
                file: file_record_of(root, &row),
                passages: Vec::new(),
                coverage: Coverage::complete(),
                pending_job: None,
                jobs_done: Vec::new(),
            })
            .unwrap()
            .wait()
            .unwrap();
    }

    // SPEC-0008-R38, SPEC-0007-R62: the second version does not make a file
    // with text stale, and it does make a file without text stale.
    #[test]
    fn the_second_version_bypasses_the_guard_only_for_a_file_without_text() {
        for has_passage in [true, false] {
            let (dir, store, root) = recipe_store("second");
            if has_passage {
                commit_indexed(&store, &root, &dir, Some(1), Coverage::complete());
            } else {
                commit_without_text(&store, &root, &dir, "old.txt", 1);
            }
            let mut fake = RecipeExtraction::new(1, REEXTRACTED);
            fake.versions.without_text = 2;
            let fake = Arc::new(fake);
            let executor = recipe_executor(&store, fake.clone());
            let _ = executor.fast(&recipe_job(&store, &root, "old.txt"));
            assert_eq!(
                fake.starts.lock().unwrap().len(),
                usize::from(!has_passage),
                "has a passage: {has_passage}"
            );
            let _ = store.shutdown();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    // SPEC-0008-R38: every row that is written gets the second version, with
    // text and without.
    #[test]
    fn a_file_is_stamped_with_the_version_for_files_without_text() {
        for (name, content) in [("full.txt", REEXTRACTED), ("blank.txt", "- • …")] {
            let (dir, store, root) = recipe_store("second-stamp");
            std::fs::write(dir.join("corpus").join(name), content).unwrap();
            let mut fake = RecipeExtraction::new(4, content);
            fake.versions.without_text = 5;
            let executor = recipe_executor(&store, Arc::new(fake));
            let _ = executor.fast(&recipe_job(&store, &root, name));
            let (_, version) = stored_state(&store, &root, name);
            assert_eq!(version, Some(5), "{name}");
            let _ = store.shutdown();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    // SPEC-0008-R38: a file without text that is refused again is written again
    // with the new stamp, or every later sweep would select it.
    #[test]
    fn a_refused_file_gets_the_new_stamp_when_it_is_refused_again() {
        let (dir, store, root) = recipe_store("refused");
        commit_without_text(&store, &root, &dir, "old.txt", 1);
        let mut fake = RecipeExtraction::new(1, "");
        fake.versions.without_text = 2;
        fake.malformed = true;
        let executor = recipe_executor(&store, Arc::new(fake));
        let execution = executor.fast(&recipe_job(&store, &root, "old.txt"));
        assert!(matches!(
            execution.outcome,
            JobOutcome::Skipped {
                reason: JobErrorKind::Corrupt
            }
        ));
        let (texts, version) = stored_state(&store, &root, "old.txt");
        assert!(texts.is_empty());
        assert_eq!(version, Some(2));
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R62: a partial file under a stale recipe restarts at 0; under
    // the current recipe it resumes at its stored offset (ADR-0058).
    #[test]
    fn stale_recipe_partial_file_restarts_from_the_beginning() {
        for (stored, expected_start) in [(1, 0), (2, 20)] {
            let (dir, store, root) = recipe_store("partial");
            let mut coverage = Coverage::partial(seeky_core::PartialReason::CharBudget);
            coverage.chars_indexed = 20;
            coverage.next_char = Some(20);
            commit_indexed(&store, &root, &dir, Some(stored), coverage);
            let fake = Arc::new(RecipeExtraction::new(2, REEXTRACTED));
            let executor = recipe_executor(&store, fake.clone());
            let _ = executor.fast(&recipe_job(&store, &root, "old.txt"));
            assert_eq!(
                *fake.starts.lock().unwrap(),
                vec![expected_start],
                "stamp {stored}"
            );
            let _ = store.shutdown();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    // SPEC-0007-R62: a new file skipped as `Empty` keeps a row stamped with its
    // format's current recipe.
    #[test]
    fn skip_row_is_stamped_with_its_format_recipe() {
        let (dir, store, root) = recipe_store("skip");
        std::fs::write(dir.join("corpus").join("blank.txt"), "- • …\n").unwrap();
        let fake = Arc::new(RecipeExtraction::new(4, "- • …"));
        let executor = recipe_executor(&store, fake);
        let execution = executor.fast(&recipe_job(&store, &root, "blank.txt"));
        assert!(matches!(
            execution.outcome,
            JobOutcome::Skipped {
                reason: JobErrorKind::Empty
            }
        ));
        let snapshot = store.read().unwrap();
        let file = snapshot
            .file_id_by_rel_path(&root, "blank.txt")
            .unwrap()
            .unwrap();
        assert_eq!(
            snapshot.file_extract_recipe(file).unwrap(),
            Some(seeky_core::ExtractRecipe {
                format: seeky_core::DocumentFormat::PlainText,
                version: 4,
            })
        );
        drop(snapshot);
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R62, SPEC-0008-R10/R13: a stale re-extraction that fails keeps
    // the stored version and its old stamp.
    #[test]
    fn failed_reextraction_keeps_the_stored_version_and_stamp() {
        let (dir, store, root) = recipe_store("failed");
        commit_indexed(&store, &root, &dir, Some(1), Coverage::complete());
        let mut fake = RecipeExtraction::new(2, "");
        fake.malformed = true;
        let executor = recipe_executor(&store, Arc::new(fake));
        let execution = executor.fast(&recipe_job(&store, &root, "old.txt"));
        assert!(
            !matches!(execution.outcome, JobOutcome::Done { .. }),
            "{:?}",
            execution.outcome
        );
        let (texts, version) = stored_state(&store, &root, "old.txt");
        assert_eq!(texts, vec!["QuarterlyRevenue grows every quarter"]);
        assert_eq!(version, Some(1));
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct LowerCoverageExtraction;

    impl ExtractionService for LowerCoverageExtraction {
        fn recipe_versions(
            &self,
            _format: seeky_core::DocumentFormat,
            _extension: &str,
        ) -> Option<seeky_core::RecipeVersions> {
            Some(seeky_core::RecipeVersions::same(1))
        }

        fn extract(
            &self,
            _input: &seeky_core::ExtractInput<'_>,
            _limits: &seeky_core::ExtractLimits,
            _cancel: &seeky_core::CancelToken,
        ) -> Result<seeky_core::ExtractedDocument, seeky_core::ExtractError> {
            let text = "A short partial passage from the unchanged source.";
            let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
            let mut document =
                seeky_core::ExtractedDocument::empty(seeky_core::DocumentFormat::PlainText);
            document.text = text.to_string();
            document.blocks = vec![seeky_core::Block {
                kind: seeky_core::BlockKind::Paragraph,
                span: seeky_core::TextSpan::new(0, chars),
                locator: None,
                language: None,
            }];
            document.partial.coverage =
                seeky_core::Coverage::partial(seeky_core::PartialReason::CharBudget);
            document.partial.coverage.chars_indexed = u64::from(chars);
            document.partial.coverage.next_char = Some(u64::from(chars));
            Ok(document)
        }
    }

    // SPEC-0008-R25/ADR-0058 decision 10: an unchanged file is not replaced by
    // a lower-coverage pass; the stored content and complete coverage remain.
    #[test]
    fn unchanged_lower_coverage_keeps_the_stored_version() {
        let dir = std::env::temp_dir().join(format!(
            "seeky-no-downgrade-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(
            seeky_store::StoreConfig::new(dir.clone()),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
        )
        .unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: dir.to_string_lossy().to_string(),
            })
            .unwrap()
            .wait()
            .unwrap();
        let root = store
            .read()
            .unwrap()
            .list_roots()
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let path = dir.join("unchanged.txt");
        std::fs::write(&path, "initial content that is already indexed\n").unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let mut prepared = crate::indexer::file_row(&path, &metadata);
        prepared.content = "initial content that is already indexed".to_string();
        let file = file_record_of(&root.id, &prepared);
        let mut initial_coverage = Coverage::complete();
        initial_coverage.chars_indexed = 40;
        store
            .writer()
            .submit(WriteCommand::CommitFileWithCoverage {
                file,
                passages: vec![seeky_store::PassageRecord {
                    ordinal: 0,
                    text: "initial content that is already indexed".to_string(),
                    page: None,
                    start: 0,
                    end: 39,
                    token_len: None,
                    locator: None,
                    heading_path: None,
                }],
                coverage: initial_coverage.clone(),
                pending_job: None,
                jobs_done: Vec::new(),
            })
            .unwrap()
            .wait()
            .unwrap();
        let control = Control::new();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        let executor = FileLaneExecutor::new(
            store.clone(),
            Arc::new(|| None),
            governor,
            Arc::new(IndexMetrics::default()),
            Arc::new(LowerCoverageExtraction),
            true,
            None,
            control,
            None,
        );
        let job = IndexJob {
            id: seeky_core::JobId(1),
            root_id: root.id.clone(),
            rel_path: seeky_core::RelPath("unchanged.txt".into()),
            lane: Lane::Fast,
            state: seeky_core::JobState::Pending,
            trigger: seeky_core::JobTrigger::Watcher,
            priority: seeky_core::BAND_WATCHER,
            generation: GenerationId(0),
            attempts: 0,
            not_before_ms: None,
            last_error: None,
            enqueued_at_ms: 0,
        };
        let execution = executor.fast(&job);
        assert!(matches!(
            execution.outcome,
            JobOutcome::Done { passages: 0, .. }
        ));
        assert!(
            !execution.completion_committed,
            "the scheduler still records the kept version's finished job"
        );
        {
            let snapshot = store.read().unwrap();
            let file = snapshot
                .file_id_by_rel_path(&root.id, "unchanged.txt")
                .unwrap()
                .unwrap();
            assert_eq!(snapshot.passages_for_file(file).unwrap().len(), 1);
            assert_eq!(
                snapshot.passages_for_file(file).unwrap()[0].text,
                "initial content that is already indexed"
            );
            assert_eq!(
                snapshot.file_coverage(file).unwrap(),
                Some(initial_coverage)
            );
        }
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn provider_micro_batches_respect_window_and_memory_caps() {
        let hint = GovernorHint {
            indexing_max_batch_size: 128,
            indexing_max_batch_tokens: 32_768,
            ..GovernorHint::default()
        };
        let reference = GovernorCeilings::R3_BUDGET_BYTES;
        let standard = inference_hint(hint, Some((32, 8192)), reference);
        assert_eq!(
            (
                standard.indexing_max_batch_size,
                standard.indexing_max_batch_tokens
            ),
            (32, 8192)
        );
        let static_provider = inference_hint(hint, Some((8, 8192)), reference / 2);
        assert_eq!(
            (
                static_provider.indexing_max_batch_size,
                static_provider.indexing_max_batch_tokens
            ),
            (4, 4096)
        );
        let smaller_window = inference_hint(standard, Some((128, 32_768)), reference);
        assert_eq!(smaller_window, standard);
    }

    struct RecordingEmbedder {
        descriptor: ActiveModelDescriptor,
        hints: Mutex<Vec<GovernorHint>>,
        releases: AtomicUsize,
    }

    impl RecordingEmbedder {
        fn new() -> Self {
            Self {
                descriptor: ActiveModelDescriptor {
                    role: ModelRole::Embedding,
                    id: "recording-test".into(),
                    revision: "rev1".into(),
                    component: "text".into(),
                    modality: Modality::Text,
                    variant_id: "fp32".into(),
                    precision: Precision::Fp32,
                    provider: ProviderKind::Cpu,
                    dimension: Some(4),
                    space_id: Some("recording-space".into()),
                    parity_group: Some("cpu".into()),
                    tokenizer_revision: None,
                    preprocessing: "none".into(),
                    sha256: "0".repeat(64),
                },
                hints: Mutex::new(Vec::new()),
                releases: AtomicUsize::new(0),
            }
        }

        fn releases(&self) -> usize {
            self.releases.load(Ordering::SeqCst)
        }
    }

    impl TextEmbedder for RecordingEmbedder {
        fn descriptor(&self) -> &ActiveModelDescriptor {
            &self.descriptor
        }

        fn dimension(&self) -> u32 {
            4
        }

        fn embed_query(&self, _text: &str) -> Result<TaggedVector, InferError> {
            Ok(TaggedVector {
                space_id: "recording-space".into(),
                parity_group: Some("cpu".into()),
                modality: Modality::Text,
                values: vec![1.0, 0.0, 0.0, 0.0],
            })
        }

        fn embed_passages(
            &self,
            passages: &[&str],
            _cancel: &CancelToken,
        ) -> Result<Vec<TaggedVector>, InferError> {
            Ok(passages
                .iter()
                .map(|_| TaggedVector {
                    space_id: "recording-space".into(),
                    parity_group: Some("cpu".into()),
                    modality: Modality::Text,
                    values: vec![1.0, 0.0, 0.0, 0.0],
                })
                .collect())
        }

        fn apply_governor_hint(&self, hint: GovernorHint) -> Result<(), InferError> {
            self.hints.lock().unwrap().push(hint);
            Ok(())
        }

        fn release_indexing_session(&self) {
            self.releases.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn sync_embedder_hint_pushes_initial_and_full_speed_transitions_without_duplicates() {
        let dir = std::env::temp_dir().join(format!("seeky-lanes-hint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(
            seeky_store::StoreConfig::new(dir.clone()),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
        )
        .unwrap();
        let control = Control::new();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        let embedder = Arc::new(RecordingEmbedder::new());
        let embedder_clone = Arc::clone(&embedder);
        let executor = FileLaneExecutor::new(
            store.clone(),
            Arc::new(move || Some(Arc::clone(&embedder_clone) as Arc<dyn TextEmbedder>)),
            governor.clone(),
            Arc::new(IndexMetrics::default()),
            Arc::new(seeky_extract::InProcessExtraction::new()),
            false,
            None,
            control,
            None,
        );

        let default_hint = governor.hint();
        executor.sync_embedder_hint(embedder.as_ref(), default_hint);
        // Repeating the same hint does not call `apply_governor_hint` again.
        executor.sync_embedder_hint(embedder.as_ref(), default_hint);
        assert_eq!(embedder.hints.lock().unwrap().as_slice(), &[default_hint]);

        // Switching to FullSpeed pushes its hint: more threads, the same batch.
        governor.set_mode(GovernorMode::FullSpeed).unwrap();
        let full_hint = governor.hint();
        assert_eq!(
            full_hint.indexing_max_batch_size,
            default_hint.indexing_max_batch_size
        );
        executor.sync_embedder_hint(embedder.as_ref(), full_hint);
        assert_eq!(
            embedder.hints.lock().unwrap().as_slice(),
            &[default_hint, full_hint]
        );

        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R50: the 80 % band halves the next window's caps.
    #[test]
    fn pressure_scale_reduces_the_next_window() {
        let dir =
            std::env::temp_dir().join(format!("seeky-lanes-pressure-hint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(
            seeky_store::StoreConfig::new(dir.clone()),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
        )
        .unwrap();
        let control = Control::new();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        let embedder = Arc::new(RecordingEmbedder::new());
        let embedder_clone = Arc::clone(&embedder);
        let executor = FileLaneExecutor::new(
            store.clone(),
            Arc::new(move || Some(Arc::clone(&embedder_clone) as Arc<dyn TextEmbedder>)),
            governor.clone(),
            Arc::new(IndexMetrics::default()),
            Arc::new(seeky_extract::InProcessExtraction::new()),
            false,
            None,
            control,
            None,
        );
        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        governor.observe_memory(ceiling * 85 / 100);
        let base = governor.hint();
        let hint = executor.sync_embedder_hint(embedder.as_ref(), base);
        assert_eq!(
            hint.indexing_max_batch_size,
            ((base.indexing_max_batch_size as u64 * 50 / 100).max(1)) as usize
        );
        assert_eq!(
            hint.indexing_max_batch_tokens,
            ((base.indexing_max_batch_tokens as u64 * 50 / 100).max(512)) as usize
        );
        assert_eq!(
            embedder.hints.lock().unwrap().last().copied(),
            Some(hint),
            "the reduced hint is what the embedder received"
        );

        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R50: full speed still obeys the pressure scale.
    #[test]
    fn full_speed_does_not_bypass_memory_pressure() {
        let dir =
            std::env::temp_dir().join(format!("seeky-lanes-full-pressure-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(
            seeky_store::StoreConfig::new(dir.clone()),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
        )
        .unwrap();
        let control = Control::new();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        let embedder = Arc::new(RecordingEmbedder::new());
        let embedder_clone = Arc::clone(&embedder);
        let executor = FileLaneExecutor::new(
            store.clone(),
            Arc::new(move || Some(Arc::clone(&embedder_clone) as Arc<dyn TextEmbedder>)),
            governor.clone(),
            Arc::new(IndexMetrics::default()),
            Arc::new(seeky_extract::InProcessExtraction::new()),
            false,
            None,
            control,
            None,
        );
        governor.set_mode(GovernorMode::FullSpeed).unwrap();
        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        governor.observe_memory(ceiling * 85 / 100);
        let base = governor.hint();
        let hint = executor.sync_embedder_hint(embedder.as_ref(), base);
        assert_eq!(hint.indexing_threads, base.indexing_threads);
        assert_eq!(
            hint.indexing_max_batch_size,
            ((base.indexing_max_batch_size as u64 * 50 / 100).max(1)) as usize
        );
        assert_eq!(governor.status().mode, GovernorMode::FullSpeed);

        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R50: the pressure floor never raises a cap that is already
    // smaller than the floor.
    #[test]
    fn pressure_scale_never_increases_a_small_cap() {
        let hint = GovernorHint {
            indexing_threads: 1,
            indexing_max_batch_size: 1,
            indexing_max_batch_tokens: 256,
            allow_discrete_gpu: false,
            ..GovernorHint::default()
        };
        let scaled = apply_pressure_scale(hint, 50);
        assert_eq!(scaled.indexing_max_batch_size, 1);
        assert_eq!(scaled.indexing_max_batch_tokens, 256);
    }

    fn pressure_executor(
        source: EmbedderSource,
        loaded: EmbedderSource,
    ) -> (Store, PathBuf, FileLaneExecutor) {
        let dir = std::env::temp_dir().join(format!(
            "seeky-lanes-pressure-exec-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(
            seeky_store::StoreConfig::new(dir.clone()),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
        )
        .unwrap();
        let control = Control::new();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        let executor = FileLaneExecutor::new(
            store.clone(),
            source,
            governor,
            Arc::new(IndexMetrics::default()),
            Arc::new(seeky_extract::InProcessExtraction::new()),
            false,
            None,
            control,
            None,
        )
        .with_loaded_embedder(loaded);
        (store, dir, executor)
    }

    // SPEC-0007-R50: the hook releases the loaded embedding session.
    #[test]
    fn memory_pressure_release_is_idempotent() {
        let embedder = Arc::new(RecordingEmbedder::new());
        let source = Arc::clone(&embedder);
        let loaded = Arc::clone(&embedder);
        let (store, dir, executor) = pressure_executor(
            Arc::new(move || Some(Arc::clone(&source) as Arc<dyn TextEmbedder>)),
            Arc::new(move || Some(Arc::clone(&loaded) as Arc<dyn TextEmbedder>)),
        );
        executor.on_memory_pressure(Lane::Semantic);
        executor.on_memory_pressure(Lane::Semantic);
        assert_eq!(embedder.releases(), 2);
        executor.on_memory_pressure(Lane::Fast);
        assert_eq!(embedder.releases(), 2, "the fast lane is not released");
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R50: relief never loads a missing embedder.
    #[test]
    fn memory_pressure_never_loads_a_missing_embedder() {
        let (store, dir, executor) = pressure_executor(
            Arc::new(|| panic!("the load source must not be called")),
            Arc::new(|| None),
        );
        executor.on_memory_pressure(Lane::Semantic);
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R50, ADR-0071
    #[test]
    fn stage1_relief_releases_indexing_ocr_and_store_without_touching_reranker_or_query() {
        let embedder = Arc::new(RecordingEmbedder::new());
        let source = Arc::clone(&embedder);
        let loaded = Arc::clone(&embedder);
        let reranker_drops = Arc::new(AtomicUsize::new(0));
        let embedder_drops = Arc::new(AtomicUsize::new(0));
        let trims = Arc::new(AtomicUsize::new(0));
        let (store, dir, executor) = pressure_executor(
            Arc::new(move || Some(Arc::clone(&source) as Arc<dyn TextEmbedder>)),
            Arc::new(move || Some(Arc::clone(&loaded) as Arc<dyn TextEmbedder>)),
        );
        let r_drops = Arc::clone(&reranker_drops);
        let e_drops = Arc::clone(&embedder_drops);
        let t_count = Arc::clone(&trims);
        let executor = executor
            .with_reranker_releaser(Arc::new(move || {
                r_drops.fetch_add(1, Ordering::SeqCst);
                true
            }))
            .with_idle_embedder_releaser(Arc::new(move || {
                e_drops.fetch_add(1, Ordering::SeqCst);
                true
            }))
            .with_memory_trimmer(Arc::new(move || {
                t_count.fetch_add(1, Ordering::SeqCst);
            }));

        executor.on_memory_pressure_stage(
            Lane::Semantic,
            super::super::PressureReliefStage::IndexingAndStore,
        );
        assert_eq!(embedder.releases(), 1, "indexing session must be released");
        assert_eq!(reranker_drops.load(Ordering::SeqCst), 0);
        assert_eq!(embedder_drops.load(Ordering::SeqCst), 0);
        assert_eq!(trims.load(Ordering::SeqCst), 0);
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R50, ADR-0071
    #[test]
    fn stage2_relief_releases_idle_reranker_and_trims_memory() {
        let embedder = Arc::new(RecordingEmbedder::new());
        let source = Arc::clone(&embedder);
        let loaded = Arc::clone(&embedder);
        let reranker_drops = Arc::new(AtomicUsize::new(0));
        let embedder_drops = Arc::new(AtomicUsize::new(0));
        let trims = Arc::new(AtomicUsize::new(0));
        let (store, dir, executor) = pressure_executor(
            Arc::new(move || Some(Arc::clone(&source) as Arc<dyn TextEmbedder>)),
            Arc::new(move || Some(Arc::clone(&loaded) as Arc<dyn TextEmbedder>)),
        );
        let r_drops = Arc::clone(&reranker_drops);
        let e_drops = Arc::clone(&embedder_drops);
        let t_count = Arc::clone(&trims);
        let executor = executor
            .with_reranker_releaser(Arc::new(move || {
                r_drops.fetch_add(1, Ordering::SeqCst);
                true
            }))
            .with_idle_embedder_releaser(Arc::new(move || {
                e_drops.fetch_add(1, Ordering::SeqCst);
                true
            }))
            .with_memory_trimmer(Arc::new(move || {
                t_count.fetch_add(1, Ordering::SeqCst);
            }));

        executor.on_memory_pressure_stage(
            Lane::Semantic,
            super::super::PressureReliefStage::RerankerAndTrim,
        );
        assert_eq!(reranker_drops.load(Ordering::SeqCst), 1);
        assert_eq!(trims.load(Ordering::SeqCst), 1);
        assert_eq!(embedder_drops.load(Ordering::SeqCst), 0);
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R50, ADR-0071
    #[test]
    fn stage3_relief_releases_idle_embedder_only_when_no_query_is_active() {
        let embedder = Arc::new(RecordingEmbedder::new());
        let source = Arc::clone(&embedder);
        let loaded = Arc::clone(&embedder);
        let embedder_drops = Arc::new(AtomicUsize::new(0));
        let trims = Arc::new(AtomicUsize::new(0));
        let (store, dir, executor) = pressure_executor(
            Arc::new(move || Some(Arc::clone(&source) as Arc<dyn TextEmbedder>)),
            Arc::new(move || Some(Arc::clone(&loaded) as Arc<dyn TextEmbedder>)),
        );
        let control = executor.control.clone();
        let e_drops = Arc::clone(&embedder_drops);
        let t_count = Arc::clone(&trims);
        let executor = executor
            .with_idle_embedder_releaser(Arc::new(move || {
                e_drops.fetch_add(1, Ordering::SeqCst);
                true
            }))
            .with_memory_trimmer(Arc::new(move || {
                t_count.fetch_add(1, Ordering::SeqCst);
            }));

        // Active query must prevent Stage 3 from dropping the embedder.
        let query_guard = control.query_guard();
        executor.on_memory_pressure_stage(
            Lane::Semantic,
            super::super::PressureReliefStage::IdleEmbedderAndTrim,
        );
        assert_eq!(
            embedder_drops.load(Ordering::SeqCst),
            0,
            "Stage 3 must not drop embedder while a search query is active"
        );
        assert_eq!(trims.load(Ordering::SeqCst), 0);
        drop(query_guard);

        // Once the query completes, Stage 3 drops the idle embedder and trims.
        executor.on_memory_pressure_stage(
            Lane::Semantic,
            super::super::PressureReliefStage::IdleEmbedderAndTrim,
        );
        assert_eq!(embedder_drops.load(Ordering::SeqCst), 1);
        assert_eq!(trims.load(Ordering::SeqCst), 1);
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0008-R6: jobs of a class that was turned off wait for their removal;
    // a document's batch does not embed them on the way.
    #[test]
    fn companions_of_a_class_that_is_off_are_left_alone() {
        let dir = std::env::temp_dir().join(format!(
            "seeky-lanes-companion-class-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let corpus = dir.join("corpus");
        std::fs::create_dir_all(&corpus).unwrap();
        let store = Store::open(
            seeky_store::StoreConfig::new(dir.join("data")),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
        )
        .unwrap();
        let write = |command| store.writer().submit(command).unwrap().wait().unwrap();
        write(WriteCommand::AddRoot {
            path: corpus.to_string_lossy().into_owned(),
        });
        let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
        let generation = GenerationId(1);
        for (name, enqueued_at_ms) in [("note.txt", 1), ("main.rs", 2), ("other.txt", 3)] {
            let path = corpus.join(name);
            let text = format!("text of {name}");
            std::fs::write(&path, &text).unwrap();
            let mut row = crate::indexer::file_row(&path, &std::fs::metadata(&path).unwrap());
            row.content.clone_from(&text);
            write(WriteCommand::CommitFile {
                file: file_record_of(&root_id, &row),
                passages: vec![seeky_store::PassageRecord {
                    ordinal: 0,
                    end: i64::try_from(text.len()).unwrap(),
                    text,
                    page: None,
                    start: 0,
                    token_len: None,
                    locator: None,
                    heading_path: None,
                }],
                jobs_done: Vec::new(),
            });
            write(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
                root_id: root_id.clone(),
                rel_path: seeky_core::RelPath(name.into()),
                lane: Lane::Semantic,
                generation,
                trigger: seeky_core::JobTrigger::BulkScan,
                priority: seeky_core::BAND_BULK,
                enqueued_at_ms,
            }]));
        }
        let head = store
            .read()
            .unwrap()
            .job_row(&root_id, "note.txt", Lane::Semantic, generation)
            .unwrap()
            .unwrap();

        let code = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let control = Control::new();
        control.share_class_switches(
            Arc::clone(&code),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        let embedder = Arc::new(RecordingEmbedder::new());
        let executor = FileLaneExecutor::new(
            store.clone(),
            Arc::new(move || Some(Arc::clone(&embedder) as Arc<dyn TextEmbedder>)),
            governor.clone(),
            Arc::new(IndexMetrics::default()),
            Arc::new(seeky_extract::InProcessExtraction::new()),
            false,
            None,
            control,
            None,
        );
        let companions = || {
            executor
                .collect_companions(
                    &head,
                    generation,
                    "recording-space",
                    16,
                    &governor.hint(),
                    &mut vec!["text of note.txt".to_string()],
                    &std::collections::HashSet::new(),
                )
                .into_iter()
                .map(|companion| companion.job.rel_path.as_str().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(companions(), ["main.rs", "other.txt"]);
        code.store(false, Ordering::SeqCst);
        assert_eq!(companions(), ["other.txt"]);
        store.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn companion_batching_never_steals_partial_ocr_pdf() {
        let dir =
            std::env::temp_dir().join(format!("seeky-lanes-companion-ocr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let corpus = dir.join("corpus");
        std::fs::create_dir_all(&corpus).unwrap();
        let store = Store::open(
            seeky_store::StoreConfig::new(dir.join("data")),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
        )
        .unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: corpus.to_string_lossy().into_owned(),
            })
            .unwrap()
            .wait()
            .unwrap();
        let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();

        let active_gen = GenerationId(1);

        // File A: normal text file (head job).
        let txt_path = corpus.join("note.txt");
        std::fs::write(&txt_path, "normal text content").unwrap();
        let txt_meta = std::fs::metadata(&txt_path).unwrap();
        let mut txt_row = crate::indexer::file_row(&txt_path, &txt_meta);
        txt_row.content = "normal text content".into();
        let txt_file = file_record_of(&root_id, &txt_row);
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file: txt_file,
                passages: vec![seeky_store::PassageRecord {
                    ordinal: 0,
                    text: "normal text content".into(),
                    page: None,
                    start: 0,
                    end: 19,
                    token_len: None,
                    locator: None,
                    heading_path: None,
                }],
                jobs_done: Vec::new(),
            })
            .unwrap()
            .wait()
            .unwrap();

        // File B: scanned PDF whose fast lane recorded `ImageOnly` and whose
        // first OCR pass already committed page 1 passages, leaving its
        // semantic job pending for pages 2..N.
        let pdf_path = corpus.join("scanned.pdf");
        std::fs::write(&pdf_path, b"%PDF-1.4\n%%EOF").unwrap();
        let pdf_meta = std::fs::metadata(&pdf_path).unwrap();
        let mut pdf_row = crate::indexer::file_row(&pdf_path, &pdf_meta);
        pdf_row.content = "ocr page one text".into();
        let pdf_file = file_record_of(&root_id, &pdf_row);
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file: pdf_file,
                passages: vec![seeky_store::PassageRecord {
                    ordinal: 0,
                    text: "ocr page one text".into(),
                    page: Some(1),
                    start: 0,
                    end: 17,
                    token_len: None,
                    locator: None,
                    heading_path: None,
                }],
                jobs_done: Vec::new(),
            })
            .unwrap()
            .wait()
            .unwrap();
        // Enqueue semantic jobs for both files + fast-lane `ImageOnly` for PDF.
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![
                seeky_core::NewJob {
                    root_id: root_id.clone(),
                    rel_path: seeky_core::RelPath("note.txt".into()),
                    lane: Lane::Semantic,
                    generation: active_gen,
                    trigger: seeky_core::JobTrigger::BulkScan,
                    priority: seeky_core::BAND_BULK,
                    enqueued_at_ms: 1,
                },
                seeky_core::NewJob {
                    root_id: root_id.clone(),
                    rel_path: seeky_core::RelPath("scanned.pdf".into()),
                    lane: Lane::Semantic,
                    generation: active_gen,
                    trigger: seeky_core::JobTrigger::BulkScan,
                    priority: seeky_core::BAND_BULK,
                    enqueued_at_ms: 2,
                },
                seeky_core::NewJob {
                    root_id: root_id.clone(),
                    rel_path: seeky_core::RelPath("scanned.pdf".into()),
                    lane: Lane::Fast,
                    generation: GenerationId(0),
                    trigger: seeky_core::JobTrigger::BulkScan,
                    priority: seeky_core::BAND_BULK,
                    enqueued_at_ms: 1,
                },
            ]))
            .unwrap()
            .wait()
            .unwrap();
        let fast_pdf = store
            .read()
            .unwrap()
            .job_row(&root_id, "scanned.pdf", Lane::Fast, GenerationId(0))
            .unwrap()
            .unwrap();
        store
            .writer()
            .submit(WriteCommand::FinishJob {
                id: fast_pdf.id,
                outcome: JobOutcome::Skipped {
                    reason: JobErrorKind::ImageOnly,
                },
            })
            .unwrap()
            .wait()
            .unwrap();

        let head_job = store
            .read()
            .unwrap()
            .job_row(&root_id, "note.txt", Lane::Semantic, active_gen)
            .unwrap()
            .unwrap();

        let control = Control::new();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        let embedder = Arc::new(RecordingEmbedder::new());
        let executor = FileLaneExecutor::new(
            store.clone(),
            Arc::new(move || Some(Arc::clone(&embedder) as Arc<dyn TextEmbedder>)),
            governor.clone(),
            Arc::new(IndexMetrics::default()),
            Arc::new(seeky_extract::InProcessExtraction::new()),
            false,
            None,
            control,
            None,
        );
        let mut combined = vec!["normal text content".to_string()];
        let companions = executor.collect_companions(
            &head_job,
            active_gen,
            "recording-space",
            16,
            &governor.hint(),
            &mut combined,
            &std::collections::HashSet::new(),
        );
        assert!(
            companions
                .iter()
                .all(|comp| comp.job.rel_path.as_str() != "scanned.pdf"),
            "companion batching must never steal an OCR-candidate PDF: {:?}",
            companions
                .iter()
                .map(|c| c.job.rel_path.as_str())
                .collect::<Vec<_>>()
        );

        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ocr_pause_and_quiesce_skip_embedding_pass() {
        struct CountingPassEmbedder {
            descriptor: ActiveModelDescriptor,
            embed_calls: std::sync::atomic::AtomicUsize,
        }
        impl TextEmbedder for CountingPassEmbedder {
            fn descriptor(&self) -> &ActiveModelDescriptor {
                &self.descriptor
            }
            fn dimension(&self) -> u32 {
                4
            }
            fn embed_passages(
                &self,
                passages: &[&str],
                _cancel: &CancelToken,
            ) -> Result<Vec<TaggedVector>, InferError> {
                self.embed_calls
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(passages
                    .iter()
                    .map(|_| TaggedVector {
                        values: vec![1.0, 0.0, 0.0, 0.0],
                        space_id: "recording-space".into(),
                        parity_group: Some("cpu".into()),
                        modality: Modality::Text,
                    })
                    .collect())
            }
            fn embed_query(&self, _query: &str) -> Result<TaggedVector, InferError> {
                Ok(TaggedVector {
                    values: vec![1.0, 0.0, 0.0, 0.0],
                    space_id: "recording-space".into(),
                    parity_group: Some("cpu".into()),
                    modality: Modality::Text,
                })
            }
            fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
                Ok(())
            }
        }
        struct TwoPageRasterizer;
        impl seeky_extract::PageRasterizer for TwoPageRasterizer {
            fn render(
                &self,
                page: u32,
                request: &seeky_extract::RasterRequest<'_>,
            ) -> Result<seeky_extract::PageImage, seeky_extract::RasterError> {
                seeky_extract::PageImage::new(
                    page,
                    1,
                    1,
                    vec![u8::try_from(page).unwrap_or(1), 10, 20],
                    request.dpi,
                    request.preprocessing_version,
                )
            }
            fn page_count(&self) -> Result<u32, seeky_extract::RasterError> {
                Ok(2)
            }
        }
        struct TwoPageRasterizers;
        impl crate::indexing::OcrRasterizers for TwoPageRasterizers {
            fn rasterizer(
                &self,
                _path: &std::path::Path,
            ) -> Result<(Arc<dyn seeky_extract::PageRasterizer>, u32), seeky_extract::RasterError>
            {
                Ok((Arc::new(TwoPageRasterizer), 2))
            }
        }
        struct TriggerOnPageOneOcr {
            identity: seeky_core::OcrCapabilityIdentity,
            on_page_one: Arc<dyn Fn() + Send + Sync>,
        }
        impl seeky_core::OcrEngine for TriggerOnPageOneOcr {
            fn identity(&self) -> &seeky_core::OcrCapabilityIdentity {
                &self.identity
            }
            fn supported_languages(&self) -> &[String] {
                &[]
            }
            fn recognize_page_detailed(
                &self,
                _image: seeky_core::ImageInput<'_>,
                _cancel: &CancelToken,
            ) -> Result<seeky_core::OcrPageText, InferError> {
                (self.on_page_one)();
                Ok(seeky_core::OcrPageText {
                    text: "ocr page text".into(),
                    lines: vec![seeky_core::OcrLine {
                        text: "ocr page text".into(),
                        confidence: Some(0.95),
                    }],
                    mean_confidence: Some(0.95),
                    stage_timings: None,
                })
            }
        }

        for mode_label in ["paused", "quiesced"] {
            let dir = std::env::temp_dir().join(format!(
                "seeky-lanes-ocr-{mode_label}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let corpus = dir.join("corpus");
            std::fs::create_dir_all(&corpus).unwrap();
            let pdf_path = corpus.join("scan.pdf");
            std::fs::write(&pdf_path, b"%PDF-1.4\n%%EOF").unwrap();

            let store = Store::open(
                seeky_store::StoreConfig::new(dir.join("data")),
                Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
            )
            .unwrap();
            store
                .writer()
                .submit(WriteCommand::AddRoot {
                    path: corpus.to_string_lossy().into_owned(),
                })
                .unwrap()
                .wait()
                .unwrap();
            let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
            let meta = std::fs::metadata(&pdf_path).unwrap();
            let row = crate::indexer::file_row(&pdf_path, &meta);
            store
                .writer()
                .submit(WriteCommand::CommitFile {
                    file: file_record_of(&root_id, &row),
                    passages: Vec::new(),
                    jobs_done: Vec::new(),
                })
                .unwrap()
                .wait()
                .unwrap();
            let descriptor = RecordingEmbedder::new().descriptor;
            let defaults = seeky_store::BackendDefaults::default();
            let recipe = seeky_core::GenerationRecipe {
                format: seeky_core::GenerationRecipe::FORMAT,
                channel: seeky_core::ChannelId::text(),
                space: descriptor.space_recipe(seeky_store::TEXT_INPUT_RECIPE_VERSION),
                chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.into()),
                lexical: Some(defaults.lexical),
                filename: Some(defaults.filename),
                vectors: vec![seeky_core::VectorChoice {
                    modality: Modality::Text,
                    backend: defaults.vector,
                    encoding: "f32le".into(),
                    metric: seeky_core::Metric::Dot,
                }],
            };
            store.ensure_text_generation(recipe).unwrap();
            let active_gen = store.read().unwrap().text().expect("text gen").generation;
            store
                .writer()
                .submit(WriteCommand::EnqueueJobs(vec![
                    seeky_core::NewJob {
                        root_id: root_id.clone(),
                        rel_path: seeky_core::RelPath("scan.pdf".into()),
                        lane: Lane::Fast,
                        generation: GenerationId(0),
                        trigger: JobTrigger::BulkScan,
                        priority: seeky_core::BAND_BULK,
                        enqueued_at_ms: 1,
                    },
                    seeky_core::NewJob {
                        root_id: root_id.clone(),
                        rel_path: seeky_core::RelPath("scan.pdf".into()),
                        lane: Lane::Semantic,
                        generation: active_gen,
                        trigger: JobTrigger::BulkScan,
                        priority: seeky_core::BAND_BULK,
                        enqueued_at_ms: 1,
                    },
                ]))
                .unwrap()
                .wait()
                .unwrap();
            let fast_job = store
                .read()
                .unwrap()
                .job_row(&root_id, "scan.pdf", Lane::Fast, GenerationId(0))
                .unwrap()
                .unwrap();
            store
                .writer()
                .submit(WriteCommand::FinishJob {
                    id: fast_job.id,
                    outcome: JobOutcome::Skipped {
                        reason: JobErrorKind::ImageOnly,
                    },
                })
                .unwrap()
                .wait()
                .unwrap();
            let sem_job = store
                .read()
                .unwrap()
                .job_row(&root_id, "scan.pdf", Lane::Semantic, active_gen)
                .unwrap()
                .unwrap();

            let control = Control::new();
            let governor = Governor::new(
                GovernorCeilings::default(),
                Arc::new(crate::indexing::SystemPower),
                Arc::new(crate::indexing::EventBus::default()),
                control.clone(),
                Arc::new(crate::indexing::SystemClock),
                false,
            );
            let quiesce_holder: Arc<Mutex<Option<crate::indexing::BenchmarkQuiesceGuard>>> =
                Arc::new(Mutex::new(None));
            let trigger: Arc<dyn Fn() + Send + Sync> = if mode_label == "paused" {
                let gov = Arc::clone(&governor);
                Arc::new(move || {
                    let _ = gov.set_mode(seeky_core::GovernorMode::Paused);
                })
            } else {
                let ctrl = control.clone();
                let holder = Arc::clone(&quiesce_holder);
                Arc::new(move || {
                    *holder.lock().unwrap() = Some(ctrl.begin_benchmark_quiesce());
                })
            };

            let gov_mode = Arc::clone(&governor);
            let ctrl_quiesced = control.clone();
            let ocr_lane = Arc::new(crate::indexing::OcrLane::production(
                crate::indexing::OcrRunConfig::default(),
                Arc::new(TwoPageRasterizers),
                Arc::new(crate::indexing::SystemClock),
                Arc::new(crate::indexing::NoMemoryPressure),
                Arc::new(move || gov_mode.status().mode),
                crate::indexing::OcrPassHooks {
                    benchmark_quiesced: Arc::new(move || ctrl_quiesced.benchmark_quiesced()),
                    ..crate::indexing::OcrPassHooks::default()
                },
            ));
            ocr_lane.install(Arc::new(TriggerOnPageOneOcr {
                identity: seeky_core::OcrCapabilityIdentity::Asset {
                    asset_id: "fake-ocr".into(),
                    revision: "r1".into(),
                },
                on_page_one: trigger,
            }));

            let embedder = Arc::new(CountingPassEmbedder {
                descriptor,
                embed_calls: std::sync::atomic::AtomicUsize::new(0),
            });
            let embedder_ref = Arc::clone(&embedder);
            let executor = FileLaneExecutor::new(
                store.clone(),
                Arc::new(move || Some(Arc::clone(&embedder_ref) as Arc<dyn TextEmbedder>)),
                governor,
                Arc::new(IndexMetrics::default()),
                Arc::new(seeky_extract::InProcessExtraction::new()),
                false,
                None,
                control,
                Some(ocr_lane),
            );

            let batch = executor.semantic_batch(&sem_job, &std::collections::HashSet::new());
            assert!(
                batch.head.interrupted,
                "{mode_label}: OCR stop must return interrupted instead of entering semantic_windows_batch"
            );
            assert_eq!(
                embedder
                    .embed_calls
                    .load(std::sync::atomic::Ordering::SeqCst),
                0,
                "{mode_label}: embedding inference must never run while paused or quiesced"
            );

            drop(quiesce_holder);
            let _ = store.shutdown();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The recipe of a text generation in the space of `descriptor`.
    fn recipe_of(descriptor: &ActiveModelDescriptor) -> seeky_core::GenerationRecipe {
        let defaults = seeky_store::BackendDefaults::default();
        seeky_core::GenerationRecipe {
            format: seeky_core::GenerationRecipe::FORMAT,
            channel: seeky_core::ChannelId::text(),
            space: descriptor.space_recipe(seeky_store::TEXT_INPUT_RECIPE_VERSION),
            chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.into()),
            lexical: Some(defaults.lexical),
            filename: Some(defaults.filename),
            vectors: vec![seeky_core::VectorChoice {
                modality: Modality::Text,
                backend: defaults.vector,
                encoding: "f32le".into(),
                metric: seeky_core::Metric::Dot,
            }],
        }
    }

    // SPEC-0006-R32, SPEC-0007-R21: while a new model fills its generation, the
    // old one still gets jobs. The new model writes nothing for them, neither to
    // the index of the old space nor to its cache.
    #[test]
    fn a_model_computes_nothing_for_the_generation_of_another_space() {
        let (dir, store, root) = recipe_store("foreign-space");
        commit_indexed(&store, &root, &dir, Some(1), Coverage::complete());
        let model = RecordingEmbedder::new();
        let mut other = model.descriptor.clone();
        other.space_id = Some("another-space".into());
        let foreign = store.ensure_text_generation(recipe_of(&other)).unwrap();
        let own = store
            .writer()
            .submit(WriteCommand::BeginGeneration(recipe_of(&model.descriptor)))
            .unwrap()
            .wait()
            .map(|_| store.read().unwrap().building_generations().unwrap()[0])
            .unwrap();
        let job = |generation: GenerationId| {
            let new = seeky_core::NewJob {
                root_id: root.clone(),
                rel_path: seeky_core::RelPath("old.txt".into()),
                lane: Lane::Semantic,
                generation,
                trigger: JobTrigger::Watcher,
                priority: seeky_core::BAND_WATCHER,
                enqueued_at_ms: 0,
            };
            let queue = WriteCommand::EnqueueJobs(vec![new]);
            store.writer().submit(queue).unwrap().wait().unwrap();
            let snapshot = store.read().unwrap();
            let row = snapshot.job_row(&root, "old.txt", Lane::Semantic, generation);
            row.unwrap().unwrap()
        };
        let control = Control::new();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        let model = Arc::new(model);
        let executor = FileLaneExecutor::new(
            store.clone(),
            Arc::new(move || Some(Arc::clone(&model) as Arc<dyn TextEmbedder>)),
            governor,
            Arc::new(IndexMetrics::default()),
            Arc::new(seeky_extract::InProcessExtraction::new()),
            false,
            None,
            control,
            None,
        );
        let run = |generation: GenerationId| {
            let before = store.commit_seq();
            let job = job(generation);
            let batch = executor.semantic_batch(&job, &std::collections::HashSet::new());
            if let Some(commit) = batch.pending_commit {
                commit.wait().unwrap();
            }
            let snapshot = store.read().unwrap();
            let file = snapshot.file_id_by_rel_path(&root, "old.txt");
            let file = file.unwrap().unwrap();
            let vectors = snapshot
                .indexed_passage_ids_for_file(generation, file)
                .unwrap()
                .len();
            // The enqueue is one write of its own.
            let written = store.commit_seq().0 - before.0 - 1;
            (batch.head.outcome, vectors, written)
        };

        let skipped = JobOutcome::Skipped {
            reason: JobErrorKind::ModelUnavailable,
        };
        assert_eq!(run(foreign), (skipped, 0, 0));
        let done = JobOutcome::Done {
            passages: 1,
            embedded: 1,
            cached: 0,
        };
        assert_eq!(run(own), (done, 1, 1), "its own generation gets the vector");
        store.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn semantic_windows_batch_skips_already_indexed_vectors() {
        let dir =
            std::env::temp_dir().join(format!("seeky-lanes-skip-indexed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let corpus = dir.join("corpus");
        std::fs::create_dir_all(&corpus).unwrap();
        let doc_path = corpus.join("doc.txt");
        std::fs::write(&doc_path, "first passage\nsecond passage").unwrap();

        let store = Store::open(
            seeky_store::StoreConfig::new(dir.join("data")),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
        )
        .unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: corpus.to_string_lossy().into_owned(),
            })
            .unwrap()
            .wait()
            .unwrap();
        let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
        let meta = std::fs::metadata(&doc_path).unwrap();
        let mut row = crate::indexer::file_row(&doc_path, &meta);
        row.content = "first passage\nsecond passage".into();
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file: file_record_of(&root_id, &row),
                passages: vec![
                    seeky_store::PassageRecord {
                        ordinal: 0,
                        text: "first passage".into(),
                        page: Some(1),
                        start: 0,
                        end: 13,
                        token_len: None,
                        locator: None,
                        heading_path: None,
                    },
                    seeky_store::PassageRecord {
                        ordinal: 1,
                        text: "second passage".into(),
                        page: Some(2),
                        start: 14,
                        end: 28,
                        token_len: None,
                        locator: None,
                        heading_path: None,
                    },
                ],
                jobs_done: Vec::new(),
            })
            .unwrap()
            .wait()
            .unwrap();

        let descriptor = RecordingEmbedder::new().descriptor;
        let defaults = seeky_store::BackendDefaults::default();
        let recipe = seeky_core::GenerationRecipe {
            format: seeky_core::GenerationRecipe::FORMAT,
            channel: seeky_core::ChannelId::text(),
            space: descriptor.space_recipe(seeky_store::TEXT_INPUT_RECIPE_VERSION),
            chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.into()),
            lexical: Some(defaults.lexical),
            filename: Some(defaults.filename),
            vectors: vec![seeky_core::VectorChoice {
                modality: Modality::Text,
                backend: defaults.vector,
                encoding: "f32le".into(),
                metric: seeky_core::Metric::Dot,
            }],
        };
        store.ensure_text_generation(recipe).unwrap();
        let active_gen = store.read().unwrap().text().expect("text gen").generation;
        let file_id = store
            .read()
            .unwrap()
            .file_id_by_rel_path(&root_id, "doc.txt")
            .unwrap()
            .unwrap();
        let passages = store.read().unwrap().passages_for_file(file_id).unwrap();
        assert_eq!(passages.len(), 2);

        // Pre-index passage 0 into vector_entries + embedding_cache (as pass 1 did).
        store
            .writer()
            .submit(WriteCommand::CommitEmbeddings {
                generation: active_gen,
                entries: vec![EmbeddedUnit {
                    unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(passages[0].id)),
                    parity_group: "cpu".into(),
                    input: embedding_input(None, &passages[0].text),
                    values: vec![1.0, 0.0, 0.0, 0.0],
                }],
                jobs_done: Vec::new(),
            })
            .unwrap()
            .wait()
            .unwrap();

        let seq_before = store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
                root_id: root_id.clone(),
                rel_path: seeky_core::RelPath("doc.txt".into()),
                lane: Lane::Semantic,
                generation: active_gen,
                trigger: JobTrigger::BulkScan,
                priority: seeky_core::BAND_BULK,
                enqueued_at_ms: 1,
            }]))
            .unwrap()
            .wait()
            .unwrap()
            .0;
        let sem_job = store
            .read()
            .unwrap()
            .job_row(&root_id, "doc.txt", Lane::Semantic, active_gen)
            .unwrap()
            .unwrap();

        let control = Control::new();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::EventBus::default()),
            control.clone(),
            Arc::new(crate::indexing::SystemClock),
            false,
        );
        let embedder = Arc::new(RecordingEmbedder::new());
        let executor = FileLaneExecutor::new(
            store.clone(),
            Arc::new(move || Some(Arc::clone(&embedder) as Arc<dyn TextEmbedder>)),
            governor,
            Arc::new(IndexMetrics::default()),
            Arc::new(seeky_extract::InProcessExtraction::new()),
            false,
            None,
            control,
            None,
        );

        let batch =
            executor.semantic_windows_batch(&sem_job, None, &std::collections::HashSet::new());
        let seq_after = batch
            .pending_commit
            .expect("semantic commit pending")
            .wait()
            .unwrap()
            .0;
        // Without skipping already-indexed vectors, `cached_entries` triggers an
        // extra synchronous `commit_vectors` before embedding passage 1 (2 commits).
        // With the fix, only the new passage 1 is committed (1 commit).
        assert_eq!(
            seq_after - seq_before,
            1,
            "already-indexed passage 0 must not trigger a redundant CommitEmbeddings write"
        );
        let indexed = store
            .read()
            .unwrap()
            .indexed_passage_ids_for_file(active_gen, file_id)
            .unwrap();
        assert_eq!(indexed.len(), 2);

        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn document_embedding_input_is_unchanged_by_code_distillation() {
        let passage = FilePassage {
            id: 7,
            text: "Renewal terms for the annual contract.".into(),
            heading_path: Some("# Contract Terms".into()),
            token_len: None,
        };
        let inputs = semantic_inputs("renewal.txt", &[passage], None);
        assert_eq!(
            inputs,
            vec![Some(embedding_input(
                Some("# Contract Terms"),
                "Renewal terms for the annual contract."
            ))]
        );
        assert_eq!(
            inputs[0].as_deref(),
            Some("# Contract Terms\nRenewal terms for the annual contract.")
        );
    }

    // SPEC-0007-R60
    #[test]
    fn renamed_file_reuses_doc_context_and_doc_head_vector() {
        let bill_text = "LUZNORTE DISTRIBUIDORA S.A.\n\
                         Referencia: 03/2026   Vencimento: 14/04/2026\n\
                         Consumo Ativo kWh: 342\n\
                         83610000002 79290048202 77102944032 02604140001\n";
        let doc_ctx = seeky_extract::extract_bilingual_date_context(bill_text, Some("pt-BR"));
        assert!(
            doc_ctx
                .as_deref()
                .is_some_and(|c| c.contains("março") && c.contains("march"))
        );

        let passage = FilePassage {
            id: 1,
            text: bill_text.into(),
            heading_path: None,
            token_len: None,
        };
        let before_rename = semantic_inputs(
            "scan_001.txt",
            std::slice::from_ref(&passage),
            doc_ctx.as_deref(),
        );
        let after_rename = semantic_inputs(
            "renamed_folder/conta_luz_2026.txt",
            &[passage],
            doc_ctx.as_deref(),
        );

        // Rename invariance: exact same embedding preimage (and thus same blake3 cache key),
        // with barcodes stripped and bilingual dates appended, and zero filename leakage.
        assert_eq!(before_rename, after_rename);
        let preimage = before_rename[0].as_deref().expect("passage-0 preimage");
        assert!(preimage.contains("LUZNORTE"));
        assert!(preimage.contains("março"));
        assert!(!preimage.contains("83610000002"));
        assert!(!preimage.contains("scan_001"));
        assert!(!preimage.contains("conta_luz_2026"));
    }
}
