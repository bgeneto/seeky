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
use super::{Control, IndexMetrics, JobExecution, JobKey, LaneExecutor};
use crate::indexing::governor::Governor;
use seeky_core::{
    CancelToken, ExtractError, ExtractLimits, ExtractionService, FileSignature, GenerationId,
    IndexJob, JobErrorKind, JobOutcome, Lane, OcrFileOutcome, TextEmbedder,
};
use seeky_store::{
    EmbedRequest, EmbeddedUnit, FileRecord, PassageRecord, Store, TEXT_INPUT_RECIPE_VERSION,
    WriteCommand,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// How long a preempted lane parks before it re-checks the query gate.
const LANE_POLL: Duration = Duration::from_millis(20);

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
        }
    }

    /// Whether the lane must stop at this boundary: shutdown, or a cancelled
    /// scope that still owns the job (SPEC-0007-R12).
    fn interrupted(&self, job: &IndexJob) -> bool {
        self.control.is_stopping() || self.control.is_cancelled(&JobKey::of(job))
    }

    /// Park while an interactive query is being served (SPEC-0007-R6). Called
    /// between batch windows, never while holding a store lock or a snapshot.
    fn yield_to_queries(&self) {
        self.control.yield_to_queries(LANE_POLL);
    }

    fn absolute(&self, job: &IndexJob) -> Option<PathBuf> {
        let snapshot = self.store.read().ok()?;
        let root = snapshot.get_root(&job.root_id).ok()??;
        let mut path = PathBuf::from(root.path);
        for component in job.rel_path.as_str().split('/') {
            if !component.is_empty() {
                path.push(component);
            }
        }
        Some(path)
    }

    fn fast(&self, job: &IndexJob) -> JobExecution {
        if self.interrupted(job) {
            return JobExecution::interrupted();
        }
        self.yield_to_queries();
        if self.interrupted(job) {
            return JobExecution::interrupted();
        }
        maybe_abort("fast-commit");
        let Some(path) = self.absolute(job) else {
            return JobExecution::uncommitted(JobOutcome::Skipped {
                reason: JobErrorKind::Vanished,
            });
        };
        let metadata = match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => {
                return JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::Vanished,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::Vanished,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                return JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::PermissionDenied,
                });
            }
            Err(_) => {
                return JobExecution::uncommitted(JobOutcome::Failed {
                    reason: JobErrorKind::Io,
                    attempts: job.attempts,
                });
            }
        };
        let observed = FileSignature::from_metadata(&metadata);
        // The committed signature is the replay guard: nothing to write, and the
        // scheduler records the completion (SPEC-0007-R10, §5.2).
        match self
            .store
            .read()
            .ok()
            .and_then(|snapshot| snapshot.document_signature(&path).ok().flatten())
        {
            Some(committed) if committed == observed => {
                return JobExecution::uncommitted(JobOutcome::Done {
                    passages: 0,
                    embedded: 0,
                    cached: 0,
                });
            }
            _ => {}
        }
        let prepared = match crate::indexer::prepare_file(
            &path,
            &metadata,
            self.extraction.as_ref(),
            &ExtractLimits::for_format(
                crate::indexer::format_of(&path).unwrap_or(seeky_core::DocumentFormat::PlainText),
            ),
            &CancelToken::new(),
            self.plan.as_ref(),
        ) {
            Ok(prepared) => prepared,
            // A document with no extractable text keeps its file row and
            // filename entry and is recorded with the typed `Empty`/`ImageOnly`
            // reason, never dropped silently (SPEC-0008-R8). Every other
            // extraction failure commits nothing (SPEC-0008-R10, R13).
            Err(error) => {
                let reason = error.job_error_kind();
                if matches!(
                    error,
                    crate::indexer::PrepareError::Extraction(
                        ExtractError::Empty | ExtractError::ImageOnly
                    )
                ) {
                    let file =
                        file_record_of(&job.root_id, &crate::indexer::file_row(&path, &metadata));
                    // The row carries no passage and no completion: the job row
                    // below keeps the typed skip reason, so health and the UI
                    // can tell "no text" from "not indexed".
                    if let Err(store_error) = self
                        .store
                        .writer()
                        .submit(WriteCommand::CommitFile {
                            file,
                            passages: Vec::new(),
                            jobs_done: Vec::new(),
                        })
                        .and_then(seeky_store::Pending::wait)
                    {
                        return JobExecution::uncommitted(JobOutcome::Failed {
                            reason: super::store_error_kind(&store_error),
                            attempts: job.attempts,
                        });
                    }
                }
                return JobExecution::uncommitted(JobOutcome::Skipped { reason });
            }
        };
        let passages = passage_records_of(&prepared);
        let count = u32::try_from(passages.len()).unwrap_or(u32::MAX);
        let file = file_record_of(&job.root_id, &prepared);
        // One `CommitFile` per file; the writer batches commands into one
        // transaction bounded by its unit/time budget (SPEC-0006-R8, R16).
        match self
            .store
            .writer()
            .submit(WriteCommand::CommitFile {
                file,
                passages,
                jobs_done: vec![job.id],
            })
            .and_then(seeky_store::Pending::wait)
        {
            Ok(_) => JobExecution::committed(JobOutcome::Done {
                passages: count,
                embedded: 0,
                cached: 0,
            }),
            Err(error) => commit_failure(&error, job.attempts),
        }
    }

    fn semantic(&self, job: &IndexJob) -> JobExecution {
        if self.lexical_only {
            return JobExecution::uncommitted(JobOutcome::Skipped {
                reason: JobErrorKind::ModelUnavailable,
            });
        }
        if self.interrupted(job) {
            return JobExecution::interrupted();
        }
        let Some(path) = self.absolute(job) else {
            return JobExecution::uncommitted(JobOutcome::Skipped {
                reason: JobErrorKind::Vanished,
            });
        };
        // The OCR step is this file's semantic work, not a fourth lane
        // (SPEC-0009-R22, §4.4; D-0171). It runs before the windows so the
        // transcribed pages are embedded by the same job, and it holds no store
        // lock and no snapshot across a page (R23).
        let mut ocr = None;
        if let Some(lane) = &self.ocr
            && self.ocr_candidate(job)
        {
            let store = super::StoreOcrProvenance::new(self.store.clone());
            let (cancel, _guard) = self.control.cancel_token(job);
            match lane.step(self.file_id_of(job), &path, &store, &cancel) {
                // A paused governor or a cancelled scope starts no page: the
                // job stays pending and nothing is committed (R22, R25).
                super::OcrStep::Deferred => return JobExecution::interrupted(),
                super::OcrStep::NotRun => {}
                super::OcrStep::Ran(summary) => ocr = Some(summary),
            }
        }
        self.semantic_windows(job, &path, ocr).with_ocr(ocr)
    }

    /// The file id of one job's path, for the provenance rows (SPEC-0009-R19).
    fn file_id_of(&self, job: &IndexJob) -> i64 {
        self.store
            .read()
            .ok()
            .and_then(|snapshot| {
                snapshot
                    .file_ids_under_path(&job.root_id, &self.absolute(job)?)
                    .ok()
            })
            .and_then(|files| files.first().copied())
            .map_or(-1, |file| file.0)
    }

    /// Whether this file gets an OCR step (SPEC-0009-R11, R14, R20).
    ///
    /// The store already answers it, so no second extraction runs: a file whose
    /// fast job settled `ImageOnly` has no text layer at all, so every page is
    /// a candidate; a file that already carries OCR provenance keeps that
    /// reason too, and the pass's own rule re-transcribes only the pages whose
    /// raster hash changed. A file with any text never gets an OCR step here, so
    /// no page ever carries both a text-layer passage and an OCR duplicate of
    /// itself.
    fn ocr_candidate(&self, job: &IndexJob) -> bool {
        let Ok(snapshot) = self.store.read() else {
            return false;
        };
        let fast = snapshot
            .job_row(
                &job.root_id,
                job.rel_path.as_str(),
                Lane::Fast,
                GenerationId(0),
            )
            .ok()
            .flatten();
        matches!(
            fast.and_then(|row| row.last_error),
            Some(JobErrorKind::ImageOnly)
        )
    }

    fn semantic_windows(
        &self,
        job: &IndexJob,
        path: &std::path::Path,
        ocr: Option<seeky_core::OcrJobSummary>,
    ) -> JobExecution {
        let (generation, space_key, passages) = {
            let snapshot = match self.store.read() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    return JobExecution::uncommitted(JobOutcome::Failed {
                        reason: super::store_error_kind(&error),
                        attempts: job.attempts,
                    });
                }
            };
            // Bind-on-claim: generation `0` means "the active text generation"
            // (SPEC-0007 §4.6, R9).
            let generation = if job.generation.0 == 0 {
                match snapshot.text() {
                    Some(text) => text.generation,
                    None => {
                        return JobExecution::uncommitted(JobOutcome::Skipped {
                            reason: JobErrorKind::ModelUnavailable,
                        });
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
                    return JobExecution::uncommitted(JobOutcome::Failed {
                        reason: super::store_error_kind(&error),
                        attempts: job.attempts,
                    });
                }
            };
            let Some(space_key) = space_key else {
                return JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::ModelUnavailable,
                });
            };
            let files = match snapshot.file_ids_under_path(&job.root_id, path) {
                Ok(files) => files,
                Err(error) => {
                    return JobExecution::uncommitted(JobOutcome::Failed {
                        reason: super::store_error_kind(&error),
                        attempts: job.attempts,
                    });
                }
            };
            let Some(file) = files.first().copied() else {
                // The fast lane settled the path without a file row (a skip).
                return JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::Vanished,
                });
            };
            let passages = match snapshot.passages_for_file(file) {
                Ok(passages) => passages,
                Err(error) => {
                    return JobExecution::uncommitted(JobOutcome::Failed {
                        reason: super::store_error_kind(&error),
                        attempts: job.attempts,
                    });
                }
            };
            (generation, space_key, passages)
        };
        if passages.is_empty() {
            // A file whose OCR step resolved `ImageOnly` is SPEC-0008-R24's
            // permanent skip, not a generic empty file, and the typed reason
            // rides the same event as the summary (SPEC-0009-R14, R28).
            let reason = match ocr {
                Some(summary) if summary.outcome == OcrFileOutcome::ImageOnly => {
                    JobErrorKind::ImageOnly
                }
                _ => JobErrorKind::Empty,
            };
            return JobExecution::uncommitted(JobOutcome::Skipped { reason }).with_ocr(ocr);
        }
        let inputs: Vec<String> = passages
            .iter()
            .map(|passage| embedding_input(passage.heading_path.as_deref(), &passage.text))
            .collect();
        let requests: Vec<EmbedRequest> = passages
            .iter()
            .zip(&inputs)
            .map(|(passage, input)| EmbedRequest {
                unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(passage.id)),
                input: input.clone(),
            })
            .collect();
        let lookups = match self
            .store
            .read()
            .and_then(|snapshot| snapshot.lookup_embeddings(&space_key, &requests))
        {
            Ok(lookups) => lookups,
            Err(error) => {
                return JobExecution::uncommitted(JobOutcome::Failed {
                    reason: super::store_error_kind(&error),
                    attempts: job.attempts,
                });
            }
        };
        let mut misses = Vec::new();
        let mut hits = 0u32;
        // A cache hit means "no inference", not "no vector entry": a
        // re-committed file has new passage ids whose vectors the old commit
        // deleted with the old row, so the cached values are re-materialized
        // for the current ids in one `CommitEmbeddings` (SPEC-0007-R17, R22,
        // R24). Without this the file would stay partially covered forever.
        let mut cached_entries = Vec::with_capacity(passages.len());
        for (index, lookup) in lookups.iter().enumerate() {
            match lookup {
                seeky_store::CacheLookup::Hit(values) => {
                    hits += 1;
                    cached_entries.push(EmbeddedUnit {
                        unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(
                            passages[index].id,
                        )),
                        parity_group: String::new(),
                        input: inputs[index].clone(),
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
        if misses.is_empty() {
            // Every passage is cached: no inference, and one commit that writes
            // the vectors for this file's ids and carries the completion
            // (SPEC-0007-R22).
            return self.commit_vectors(
                job,
                generation,
                cached_entries,
                Some(JobOutcome::Done {
                    passages: u32::try_from(passages.len()).unwrap_or(u32::MAX),
                    embedded: 0,
                    cached: hits,
                }),
                false,
            );
        }
        let Some(embedder) = (self.embedder)() else {
            return JobExecution::uncommitted(JobOutcome::Failed {
                reason: JobErrorKind::ModelUnavailable,
                attempts: job.attempts,
            });
        };
        // The cache hits' vectors are materialized for this file's ids first, in
        // their own transaction, so a crash between it and the windows still
        // leaves a consistent (if partial) generation (SPEC-0007-R17, R37).
        if !cached_entries.is_empty() {
            let execution = self.commit_vectors(job, generation, cached_entries, None, false);
            if execution.interrupted || (!execution.partial && !execution.completion_committed) {
                return execution;
            }
        }
        let hint = self.governor.hint();
        let mut embedded = 0u32;
        let mut cursor = 0_usize;
        while cursor < misses.len() {
            if self.interrupted(job) {
                // Earlier windows are committed and cached; the rest replays
                // from durable state (SPEC-0007-R12, R22).
                return JobExecution::interrupted();
            }
            self.yield_to_queries();
            if self.interrupted(job) {
                return JobExecution::interrupted();
            }
            // The head file's cache-missing passages in passage order, bounded
            // by the governor's batch size and token budget (SPEC-0007-R19
            // v0.6, §5.4). When they do not fill the window, it is topped up
            // with cache-missing passages of the next ready semantic jobs of
            // the same generation and no lower priority; their vectors only
            // fill the embedding cache, so those jobs later commit through the
            // cache-hit path in their own transactions (R17, R22).
            let window_texts: Vec<String> = misses[cursor..]
                .iter()
                .map(|index| inputs[*index].clone())
                .collect();
            let window = plan_window(&window_texts, &hint);
            if window.is_empty() {
                break;
            }
            let slice = &misses[cursor..cursor + window.len()];
            let head_len = slice.len();
            let room = hint.indexing_max_batch_size.saturating_sub(head_len);
            let companions = if cursor + head_len == misses.len() && room > 0 {
                let head_inputs: std::collections::HashSet<&str> =
                    misses.iter().map(|index| inputs[*index].as_str()).collect();
                let mut candidates =
                    self.companion_inputs(job, generation, &space_key, room, &head_inputs);
                let mut combined: Vec<String> =
                    slice.iter().map(|index| inputs[*index].clone()).collect();
                combined.extend(candidates.iter().cloned());
                let fit = plan_window(&combined, &hint).len().saturating_sub(head_len);
                candidates.truncate(fit);
                candidates
            } else {
                Vec::new()
            };
            let mut texts: Vec<&str> = slice.iter().map(|index| inputs[*index].as_str()).collect();
            texts.extend(companions.iter().map(String::as_str));
            let cancel = CancelToken::new();
            let mut vectors = match embedder.embed_passages(&texts, &cancel) {
                Ok(vectors) => vectors,
                Err(error) => {
                    return JobExecution::uncommitted(JobOutcome::Failed {
                        reason: match error {
                            seeky_core::InferError::Cancelled => JobErrorKind::Busy,
                            _ => JobErrorKind::Inference,
                        },
                        attempts: job.attempts,
                    });
                }
            };
            if vectors.len() != texts.len() {
                return JobExecution::uncommitted(JobOutcome::Failed {
                    reason: JobErrorKind::Inference,
                    attempts: job.attempts,
                });
            }
            let companion_vectors = vectors.split_off(head_len);
            let entries: Vec<EmbeddedUnit> = slice
                .iter()
                .zip(vectors)
                .map(|(index, vector)| EmbeddedUnit {
                    unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(passages[*index].id)),
                    parity_group: String::new(),
                    input: inputs[*index].clone(),
                    values: vector.values,
                })
                .collect();
            embedded += u32::try_from(entries.len()).unwrap_or(u32::MAX);
            cursor += head_len;
            let last = cursor == misses.len();
            let outcome = last.then(|| JobOutcome::Done {
                passages: u32::try_from(passages.len()).unwrap_or(u32::MAX),
                embedded,
                cached: hits,
            });
            let execution = self.commit_vectors(job, generation, entries, outcome, true);
            if !companions.is_empty() {
                self.cache_companions(generation, companions, companion_vectors);
            }
            if execution.partial {
                // This window committed; the next one continues in passage
                // order until every cache-missing passage has a vector
                // (SPEC-0007-R17, R19).
                continue;
            }
            return execution;
        }
        JobExecution::uncommitted(JobOutcome::Done {
            passages: u32::try_from(passages.len()).unwrap_or(u32::MAX),
            embedded,
            cached: hits,
        })
    }

    /// Cache-missing embedding inputs of the next ready semantic jobs that may
    /// share the head job's window (SPEC-0007-R19 v0.6): the same generation
    /// (a bind-on-claim row counts when the generation is active), no lower
    /// priority than the head, not cancelled, not a source file, and with its
    /// fast job settled, so the passages are the committed version. At most
    /// `room` inputs, in claim order, without inputs the head already embeds.
    fn companion_inputs(
        &self,
        job: &IndexJob,
        generation: GenerationId,
        space_key: &str,
        room: usize,
        head_inputs: &std::collections::HashSet<&str>,
    ) -> Vec<String> {
        let Ok(snapshot) = self.store.read() else {
            return Vec::new();
        };
        let limit = room.saturating_mul(2).clamp(8, 256);
        let mut candidates = snapshot
            .ready_jobs(Lane::Semantic, Some(generation), limit)
            .unwrap_or_default();
        if snapshot.text().map(|text| text.generation) == Some(generation) {
            candidates.extend(
                snapshot
                    .ready_jobs(Lane::Semantic, None, limit)
                    .unwrap_or_default(),
            );
        }
        candidates.retain(|candidate| {
            candidate.id != job.id
                && candidate.priority <= job.priority
                && !self.control.is_cancelled(&JobKey::of(candidate))
                && super::ingress::class_of_rel_path(candidate.rel_path.as_str())
                    != Some(super::ingress::FileClass::Code)
        });
        candidates
            .sort_by_key(|candidate| (candidate.priority, candidate.enqueued_at_ms, candidate.id));
        candidates.dedup_by_key(|candidate| candidate.id);
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut out = Vec::new();
        for candidate in candidates {
            if out.len() >= room {
                break;
            }
            let fast_pending = matches!(
                snapshot.job_row(
                    &candidate.root_id,
                    candidate.rel_path.as_str(),
                    Lane::Fast,
                    GenerationId(0),
                ),
                Ok(Some(ref fast)) if fast.state == seeky_core::JobState::Pending
            );
            if fast_pending {
                continue;
            }
            let Ok(Some(root)) = snapshot.get_root(&candidate.root_id) else {
                continue;
            };
            let mut path = PathBuf::from(root.path);
            for component in candidate.rel_path.as_str().split('/') {
                if !component.is_empty() {
                    path.push(component);
                }
            }
            let Some(file) = snapshot
                .file_ids_under_path(&candidate.root_id, &path)
                .ok()
                .and_then(|files| files.first().copied())
            else {
                continue;
            };
            let Ok(passages) = snapshot.passages_for_file(file) else {
                continue;
            };
            let requests: Vec<EmbedRequest> = passages
                .iter()
                .map(|passage| EmbedRequest {
                    unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(passage.id)),
                    input: embedding_input(passage.heading_path.as_deref(), &passage.text),
                })
                .collect();
            let Ok(lookups) = snapshot.lookup_embeddings(space_key, &requests) else {
                continue;
            };
            for (request, lookup) in requests.into_iter().zip(lookups) {
                if out.len() >= room {
                    break;
                }
                if matches!(lookup, seeky_store::CacheLookup::Miss)
                    && !head_inputs.contains(request.input.as_str())
                    && seen.insert(request.input.clone())
                {
                    out.push(request.input);
                }
            }
        }
        out
    }

    /// Store the companions' vectors in the embedding cache only: no vector
    /// entry and no job completion, so each companion job still commits its
    /// own file through the cache-hit path (SPEC-0007-R19 v0.6, R22). A failed
    /// write only costs that job a re-embedding, so it is logged, not raised.
    fn cache_companions(
        &self,
        generation: GenerationId,
        inputs: Vec<String>,
        vectors: Vec<seeky_core::TaggedVector>,
    ) {
        let entries: Vec<(String, Vec<f32>)> = inputs
            .into_iter()
            .zip(vectors)
            .map(|(input, vector)| (input, vector.values))
            .collect();
        // Waited for, so the next claim of a companion job sees the cache.
        if let Err(error) = self
            .store
            .writer()
            .submit(WriteCommand::CacheEmbeddings {
                generation,
                entries,
            })
            .and_then(seeky_store::Pending::wait)
        {
            tracing::warn!(error = %error, "companion embeddings were not cached");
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
        match self
            .store
            .writer()
            .submit(WriteCommand::CommitEmbeddings {
                generation,
                entries,
                jobs_done,
            })
            .and_then(seeky_store::Pending::wait)
        {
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
            Err(error) => commit_failure(&error, job.attempts),
        }
    }

    /// Input-recipe version this build embeds under.
    #[must_use]
    pub fn input_recipe_version(&self) -> u32 {
        TEXT_INPUT_RECIPE_VERSION
    }
}

impl LaneExecutor for FileLaneExecutor {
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
}

/// Test-only process abort at a named lane boundary, mirroring the store's and
/// the reconcile's crash-test fail points (SPEC-0007-R37). Inert unless a test
/// sets `SEEKY_TWO_SPEED_ABORT` in a debug build.
fn maybe_abort(fail_point: &str) {
    if cfg!(debug_assertions)
        && std::env::var("SEEKY_TWO_SPEED_ABORT").as_deref().ok() == Some(fail_point)
    {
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
            }
        })
        .collect()
}

/// A stale job is a removal that won the race, not a data failure.
fn commit_failure(error: &seeky_store::StoreError, attempts: u32) -> JobExecution {
    if matches!(error, seeky_store::StoreError::StaleJob) {
        JobExecution::uncommitted(JobOutcome::Skipped {
            reason: JobErrorKind::Vanished,
        })
    } else {
        JobExecution::uncommitted(JobOutcome::Failed {
            reason: super::store_error_kind(error),
            attempts,
        })
    }
}
