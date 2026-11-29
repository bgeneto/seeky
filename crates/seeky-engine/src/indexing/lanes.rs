//! The two lane executors: the fast lane (no model) and the semantic lane
//! (one file's cache-missing passages per window) (SPEC-0007 §5.3-§5.5, R15-R19,
//! R22-R25).
//!
//! The executors own the data commits: `CommitFile` for the fast lane and
//! `CommitEmbeddings` for the semantic lane, each carrying its job completion.
//! They hold no store lock, no read snapshot, and no inference session across a
//! whole job, so a search never waits for them (R18).

use super::{IndexMetrics, JobExecution, LaneExecutor};
use crate::indexing::governor::Governor;
use seeky_core::{
    CancelToken, ExtractLimits, ExtractionService, FileSignature, GenerationId, JobErrorKind,
    JobOutcome, Lane, TextEmbedder,
};
use seeky_store::{
    EmbedRequest, EmbeddedUnit, FileRecord, PassageRecord, Store, TEXT_INPUT_RECIPE_VERSION,
    WriteCommand,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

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
}

impl FileLaneExecutor {
    /// An executor over one store.
    pub(crate) fn new(
        store: Store,
        embedder: EmbedderSource,
        governor: Arc<Governor>,
        metrics: Arc<IndexMetrics>,
        extraction: Arc<dyn ExtractionService>,
        lexical_only: bool,
        plan: Option<seeky_extract::ChunkPlan>,
    ) -> Self {
        Self {
            store,
            embedder,
            governor,
            metrics,
            extraction,
            lexical_only,
            plan,
        }
    }

    fn absolute(&self, job: &seeky_core::IndexJob) -> Option<PathBuf> {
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

    fn fast(&self, job: &seeky_core::IndexJob) -> JobExecution {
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
            // Every extraction failure is a typed skip, so the job commits
            // nothing and the previous version of the document stays in place
            // (SPEC-0008-R10, R13).
            Err(error) => {
                return JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: error.job_error_kind(),
                });
            }
        };
        let passages = passage_records_of(&prepared);
        let count = u32::try_from(passages.len()).unwrap_or(u32::MAX);
        let file = file_record_of(&job.root_id, &prepared);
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
            Err(error) => JobExecution::uncommitted(JobOutcome::Failed {
                reason: super::store_error_kind(&error),
                attempts: job.attempts,
            }),
        }
    }

    fn semantic(&self, job: &seeky_core::IndexJob) -> JobExecution {
        if self.lexical_only {
            return JobExecution::uncommitted(JobOutcome::Skipped {
                reason: JobErrorKind::ModelUnavailable,
            });
        }
        let Some(path) = self.absolute(job) else {
            return JobExecution::uncommitted(JobOutcome::Skipped {
                reason: JobErrorKind::Vanished,
            });
        };
        let (file, space_key, passages) = {
            let snapshot = match self.store.read() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    return JobExecution::uncommitted(JobOutcome::Failed {
                        reason: super::store_error_kind(&error),
                        attempts: job.attempts,
                    });
                }
            };
            let Some(text) = snapshot.text() else {
                return JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::ModelUnavailable,
                });
            };
            if text.generation != job.generation {
                // Only the active generation is filled in Phase 3 (§5.3).
                return JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::ModelUnavailable,
                });
            }
            let Some(space_key) = text.space_key.clone() else {
                return JobExecution::uncommitted(JobOutcome::Skipped {
                    reason: JobErrorKind::ModelUnavailable,
                });
            };
            let files = match snapshot.file_ids_under_path(&job.root_id, &path) {
                Ok(files) => files,
                Err(error) => {
                    return JobExecution::uncommitted(JobOutcome::Failed {
                        reason: super::store_error_kind(&error),
                        attempts: job.attempts,
                    });
                }
            };
            let Some(file) = files.first().copied() else {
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
            (file, space_key, passages)
        };
        let _ = file;
        if passages.is_empty() {
            return JobExecution::uncommitted(JobOutcome::Skipped {
                reason: JobErrorKind::Empty,
            });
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
        for (index, lookup) in lookups.iter().enumerate() {
            match lookup {
                seeky_store::CacheLookup::Hit(_) => hits += 1,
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
        let mut entries = Vec::with_capacity(passages.len());
        if !misses.is_empty() {
            let Some(embedder) = (self.embedder)() else {
                return JobExecution::uncommitted(JobOutcome::Failed {
                    reason: JobErrorKind::ModelUnavailable,
                    attempts: job.attempts,
                });
            };
            // One file per window, cache-missing passages in passage order, and
            // the hint's batch bound (SPEC-0007-R19, §5.4).
            let hint = self.governor.hint();
            let window = self.governor.now_ms();
            let _ = window;
            let take = misses.len().min(hint.indexing_max_batch_size.max(1));
            let window_misses = &misses[..take];
            let texts: Vec<&str> = window_misses
                .iter()
                .map(|index| inputs[*index].as_str())
                .collect();
            let cancel = seeky_core::CancelToken::new();
            let vectors = match embedder.embed_passages(&texts, &cancel) {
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
            if vectors.len() != window_misses.len() {
                return JobExecution::uncommitted(JobOutcome::Failed {
                    reason: JobErrorKind::Inference,
                    attempts: job.attempts,
                });
            }
            for (index, vector) in window_misses.iter().zip(vectors) {
                entries.push(EmbeddedUnit {
                    unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(passages[*index].id)),
                    parity_group: String::new(),
                    input: inputs[*index].clone(),
                    values: vector.values,
                });
            }
        }
        let embedded = u32::try_from(entries.len()).unwrap_or(u32::MAX);
        match self
            .store
            .writer()
            .submit(WriteCommand::CommitEmbeddings {
                generation: GenerationId(job.generation.0),
                entries,
                jobs_done: vec![job.id],
            })
            .and_then(seeky_store::Pending::wait)
        {
            Ok(_) => JobExecution::committed(JobOutcome::Done {
                passages: u32::try_from(passages.len()).unwrap_or(u32::MAX),
                embedded,
                cached: hits,
            }),
            Err(error) => JobExecution::uncommitted(JobOutcome::Failed {
                reason: super::store_error_kind(&error),
                attempts: job.attempts,
            }),
        }
    }

    /// Input-recipe version this build embeds under.
    #[must_use]
    pub fn input_recipe_version(&self) -> u32 {
        TEXT_INPUT_RECIPE_VERSION
    }
}

impl LaneExecutor for FileLaneExecutor {
    fn execute(&self, job: &seeky_core::IndexJob) -> JobExecution {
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
        content: prepared.content.clone(),
    }
}

/// The passages of one prepared file.
#[must_use]
pub fn passage_records_of(prepared: &crate::indexer::PreparedFile) -> Vec<PassageRecord> {
    prepared
        .chunks
        .iter()
        .enumerate()
        .map(|(ordinal, (text, start, end))| PassageRecord {
            ordinal: ordinal as i64,
            text: text.clone(),
            page: None,
            start: *start as i64,
            end: *end as i64,
        })
        .collect()
}
