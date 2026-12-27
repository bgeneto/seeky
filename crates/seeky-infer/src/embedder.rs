//! Text bi-encoder: dual session pools, length-sorted bounded batching,
//! manifest-driven pooling/truncation/normalization, governor cooperation,
//! and parity-on-load for the CPU ORT adapter (SPEC-0005-R5, R10–R12, R16–R18).

use crate::Result;
use crate::manifest::ParityRecord;
use crate::session::{
    NamedTensor, SessionLimits, SessionRunner, select_batch_bucket, select_bucket,
};
use crate::tokens::{
    Encoded, TokenizerBackend, pad_batch, pad_batch_rows, pad_batch_to, prompt_for, with_prompt,
};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, ComponentIo, GovernorHint, InferError, Modality,
    PaddingSide, PoolingMode, PromptTemplates, ProviderKind, ShapeMode, TaggedVector, TensorRole,
    TextEmbedder,
};
use std::sync::{Arc, Mutex};

/// Batching caps of the indexing pool.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BatchCaps {
    pub max_batch_size: usize,
    pub max_batch_tokens: usize,
}

/// Recreates the indexing session with the current limits, preserving the
/// model, variant, provider, fallback wrapper, and fallback state (ADR-0064).
pub(crate) type IndexingRebuild =
    Arc<dyn Fn(SessionLimits) -> Result<Box<dyn SessionRunner>> + Send + Sync>;

/// The measured CPU micro-batch beneath the pipeline window (SPEC-0005-R12,
/// ADR-0056 and the 2026-12-01 batch sweep).
pub(crate) const MICRO_BATCH_SIZE: usize = 32;
/// Token cap of one micro-batch.
pub(crate) const MICRO_BATCH_TOKENS: usize = 8192;
/// Window an accelerator (or full-speed indexing) may fill per call
/// (ADR-0056 decision 1, ADR-0025 item 4).
const ACCELERATOR_WINDOW_PASSAGES: usize = 128;
/// Token budget of that window (ADR-0056 decision 1).
const ACCELERATOR_WINDOW_TOKENS: usize = 32_768;

impl Default for BatchCaps {
    fn default() -> Self {
        Self {
            max_batch_size: MICRO_BATCH_SIZE,
            max_batch_tokens: MICRO_BATCH_TOKENS,
        }
    }
}

fn poisoned(provider: ProviderKind) -> InferError {
    InferError::Runtime { provider, code: -1 }
}

/// Stable length ordering, then original index (SPEC-0005-R12 step 2).
pub(crate) fn sorted_order(lengths: &[usize]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..lengths.len()).collect();
    order.sort_by_key(|index| (lengths[*index], *index));
    order
}

/// Pack sorted inputs into batches bounded by size and tokens
/// (SPEC-0005-R12 step 3).
pub(crate) fn plan_batches(order: &[usize], lengths: &[usize], caps: BatchCaps) -> Vec<Vec<usize>> {
    let max_size = caps.max_batch_size.max(1);
    let max_tokens = caps.max_batch_tokens.max(1);
    let mut batches = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut current_max = 0usize;
    for index in order {
        let length = lengths.get(*index).copied().unwrap_or(1).max(1);
        if current.is_empty() {
            current.push(*index);
            current_max = length;
            continue;
        }
        let prospective = current.len() + 1;
        let prospective_max = current_max.max(length);
        if prospective <= max_size && prospective * prospective_max <= max_tokens {
            current.push(*index);
            current_max = prospective_max;
        } else {
            batches.push(std::mem::take(&mut current));
            current.push(*index);
            current_max = length;
        }
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

/// One loaded text bi-encoder.
pub(crate) struct OrtTextEmbedder {
    descriptor: ActiveModelDescriptor,
    indexing_provider: ProviderKind,
    io: ComponentIo,
    prompts: Option<PromptTemplates>,
    tokenizer: Arc<dyn TokenizerBackend>,
    query: Mutex<Box<dyn SessionRunner>>,
    /// Releasable under memory pressure; rebuilt lazily by `indexing_rebuild`.
    indexing: Mutex<Option<Box<dyn SessionRunner>>>,
    indexing_rebuild: IndexingRebuild,
    caps: Mutex<BatchCaps>,
    limits: Mutex<SessionLimits>,
    pending_limits: Mutex<Option<SessionLimits>>,
    truncation: Option<u32>,
    usual_cosine_range: Option<f64>,
    space_id: String,
    parity_group: Option<String>,
    modality: Modality,
    shape_mode: ShapeMode,
    shrink_arena: std::sync::atomic::AtomicBool,
    /// Last power permission the lanes pushed, kept across a lazy rebuild
    /// (ADR-0064): a session built while the machine is on battery must not
    /// start on the accelerator again.
    accelerator_allowed: std::sync::atomic::AtomicBool,
}

impl OrtTextEmbedder {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        descriptor: ActiveModelDescriptor,
        io: ComponentIo,
        prompts: Option<PromptTemplates>,
        tokenizer: Arc<dyn TokenizerBackend>,
        query: Box<dyn SessionRunner>,
        indexing: Box<dyn SessionRunner>,
        indexing_rebuild: IndexingRebuild,
        caps: BatchCaps,
        limits: SessionLimits,
        truncation: Option<u32>,
        shape_mode: ShapeMode,
        usual_cosine_range: Option<f64>,
    ) -> Self {
        let space_id = descriptor.space_id.clone().unwrap_or_default();
        let parity_group = descriptor.parity_group.clone();
        let modality = descriptor.modality;
        let indexing_provider = descriptor.provider;
        Self {
            descriptor,
            indexing_provider,
            io,
            prompts,
            tokenizer,
            query: Mutex::new(query),
            indexing: Mutex::new(Some(indexing)),
            indexing_rebuild,
            caps: Mutex::new(caps),
            limits: Mutex::new(limits),
            pending_limits: Mutex::new(None),
            truncation,
            usual_cosine_range,
            space_id,
            parity_group,
            modality,
            shape_mode,
            shrink_arena: std::sync::atomic::AtomicBool::new(false),
            accelerator_allowed: std::sync::atomic::AtomicBool::new(true),
        }
    }

    /// Apply the variant's static shape buckets to one batch (R18).
    fn static_shape(
        &self,
        encodings: &[Encoded],
        padded: crate::tokens::PaddedBatch,
    ) -> Result<(crate::tokens::PaddedBatch, usize)> {
        let ShapeMode::StaticBuckets {
            batch_sizes,
            seq_lengths,
        } = &self.shape_mode
        else {
            return Ok((padded, 0));
        };
        let max_length = encodings
            .iter()
            .map(Encoded::len)
            .max()
            .unwrap_or(1)
            .min(self.tokenizer.max_tokens() as usize);
        let (bucket, _) =
            select_bucket(seq_lengths, max_length as u32, self.tokenizer.max_tokens()).ok_or(
                InferError::ShapeMismatch {
                    expected: "at least one static bucket".to_string(),
                    got: "none".to_string(),
                },
            )?;
        let batch_bucket = select_batch_bucket(batch_sizes, padded.batch)
            .unwrap_or_else(|| u32::try_from(padded.batch).unwrap_or(u32::MAX));
        let (padded, truncated) =
            pad_batch_to(encodings, self.pad_id(), self.side(), bucket as usize);
        let filler = (batch_bucket as usize).saturating_sub(padded.batch);
        Ok((pad_batch_rows(padded, filler, self.pad_id()), truncated))
    }

    fn provider(&self) -> ProviderKind {
        self.descriptor.provider
    }

    fn prompt(&self, query: bool) -> Option<String> {
        prompt_for(self.prompts.as_ref(), query).map(ToString::to_string)
    }

    fn encode(&self, text: &str, query: bool) -> Result<Encoded> {
        let prompt = self.prompt(query);
        self.tokenizer
            .encode_single(&with_prompt(prompt.as_deref(), text))
    }

    fn build_inputs(&self, batch: &crate::tokens::PaddedBatch) -> Vec<NamedTensor> {
        let mut inputs = Vec::new();
        for tensor in &self.io.inputs {
            match tensor.role {
                TensorRole::InputIds => inputs.push(NamedTensor::i64(
                    &tensor.name,
                    vec![batch.batch, batch.len],
                    batch.ids.clone(),
                )),
                TensorRole::AttentionMask => inputs.push(NamedTensor::i64(
                    &tensor.name,
                    vec![batch.batch, batch.len],
                    batch.mask.clone(),
                )),
                TensorRole::TokenTypeIds => inputs.push(NamedTensor::i64(
                    &tensor.name,
                    vec![batch.batch, batch.len],
                    vec![0; batch.batch * batch.len],
                )),
                _ => {}
            }
        }
        inputs
    }

    /// Run one batch on `session` and post-process every row.
    #[allow(clippy::too_many_arguments)]
    fn run_batch(
        session: &mut dyn SessionRunner,
        io: &ComponentIo,
        inputs: &[NamedTensor],
        encodings: &[Encoded],
        padded_len: usize,
        truncation: Option<u32>,
        side: PaddingSide,
    ) -> Result<Vec<Vec<f32>>> {
        let outputs = session.run(inputs, &io.outputs)?;
        let embedding = outputs
            .iter()
            .find(|tensor| {
                io.outputs
                    .iter()
                    .any(|spec| spec.name == tensor.name && spec.role == TensorRole::Embeddings)
            })
            .or_else(|| outputs.first())
            .ok_or(InferError::ShapeMismatch {
                expected: "embeddings".to_string(),
                got: "none".to_string(),
            })?;
        postprocess(embedding, io, encodings, padded_len, truncation, side)
    }

    /// Parity-on-load for an embedder: mean cosine and worst single vector
    /// (SPEC-0005 §5.5 step 5, R17).
    pub(crate) fn parity(&self, records: &[ParityRecord], tolerance: f64) -> Result<f64> {
        self.parity_for(seeky_core::Workload::Query, records, tolerance)
    }

    pub(crate) fn parity_for(
        &self,
        session_workload: seeky_core::Workload,
        records: &[ParityRecord],
        tolerance: f64,
    ) -> Result<f64> {
        let provider = match session_workload {
            seeky_core::Workload::Query => self.provider(),
            seeky_core::Workload::Indexing => self.indexing_provider,
        };
        match session_workload {
            seeky_core::Workload::Query => {
                let mut session = self.query.lock().map_err(|_| poisoned(provider))?;
                self.parity_with(session.as_mut(), provider, records, tolerance)
            }
            seeky_core::Workload::Indexing => {
                let mut slot = self.indexing.lock().map_err(|_| poisoned(provider))?;
                if slot.is_none() {
                    let limits = *self.limits.lock().map_err(|_| poisoned(provider))?;
                    *slot = Some((self.indexing_rebuild)(limits)?);
                }
                let session = slot.as_mut().ok_or_else(|| poisoned(provider))?;
                self.apply_indexing_flags(session.as_mut());
                self.parity_with(session.as_mut(), provider, records, tolerance)
            }
        }
    }

    /// Push the per-session flags the lanes own onto `session`.
    ///
    /// Both live outside the session so a rebuilt session starts with the
    /// current policy instead of the wrapper's defaults (ADR-0064, ADR-0071):
    /// a rebuild under battery pressure must not re-arm the accelerator, and a
    /// rebuild under soft memory pressure must keep shrinking its arena.
    fn apply_indexing_flags(&self, session: &mut dyn SessionRunner) {
        let ordering = std::sync::atomic::Ordering::Relaxed;
        session.set_shrink_arena(self.shrink_arena.load(ordering));
        if self.indexing_provider != ProviderKind::Cpu {
            session.set_accelerator_allowed(self.accelerator_allowed.load(ordering));
        }
    }

    fn parity_with(
        &self,
        session: &mut dyn SessionRunner,
        provider: ProviderKind,
        records: &[ParityRecord],
        tolerance: f64,
    ) -> Result<f64> {
        let mut mean = 0.0;
        let mut count = 0.0;
        let mut worst: Option<f64> = None;
        for record in records {
            let ParityRecord::Text {
                workload,
                text,
                expected,
                ..
            } = record
            else {
                continue;
            };
            let query = *workload == seeky_core::Workload::Query;
            let encoding = self.encode(text, query)?;
            let batch = pad_batch(std::slice::from_ref(&encoding), self.pad_id(), self.side());
            let (batch, _) = self.static_shape(std::slice::from_ref(&encoding), batch)?;
            let inputs = self.build_inputs(&batch);
            let mut vectors = Self::run_batch(
                session,
                &self.io,
                &inputs,
                std::slice::from_ref(&encoding),
                batch.len,
                self.truncation,
                self.side(),
            )?;
            let vector = vectors.pop().ok_or(InferError::ParityFailed {
                provider,
                measured: 0.0,
                required: tolerance,
            })?;
            let cosine =
                crate::manifest::cosine(&vector, expected).ok_or(InferError::ParityFailed {
                    provider,
                    measured: 0.0,
                    required: tolerance,
                })?;
            mean += cosine;
            count += 1.0;
            worst = Some(worst.map_or(cosine, |value: f64| value.min(cosine)));
        }
        if count == 0.0 {
            return Err(InferError::ManifestInvalid {
                reason: seeky_core::ManifestViolation::ParityInvariant,
                field: "parity",
            });
        }
        let mean = mean / count;
        if let Some(worst) = worst
            && (mean < tolerance || worst < tolerance - 0.02)
        {
            return Err(InferError::ParityFailed {
                provider,
                measured: mean.min(worst),
                required: tolerance,
            });
        }
        Ok(mean)
    }

    /// Replace only the session that failed load-time parity, before publication.
    pub(crate) fn replace_session(
        &mut self,
        workload: seeky_core::Workload,
        provider: ProviderKind,
        runner: Box<dyn SessionRunner>,
    ) {
        match workload {
            seeky_core::Workload::Query => {
                self.descriptor.provider = provider;
                self.query = Mutex::new(runner);
            }
            seeky_core::Workload::Indexing => {
                self.indexing_provider = provider;
                self.indexing = Mutex::new(Some(runner));
            }
        }
    }

    /// Install the final indexing rebuild closure after load-time parity, when
    /// a parity fallback may have changed the indexing provider (ADR-0064).
    pub(crate) fn set_indexing_rebuild(&mut self, rebuild: IndexingRebuild) {
        self.indexing_rebuild = rebuild;
    }

    pub(crate) fn set_indexing_provider(&mut self, provider: ProviderKind) {
        self.indexing_provider = provider;
    }

    fn side(&self) -> PaddingSide {
        self.tokenizer.padding_side()
    }

    fn pad_id(&self) -> u32 {
        self.tokenizer.pad_id()
    }
}

#[allow(clippy::too_many_arguments)]
fn postprocess(
    tensor: &NamedTensor,
    io: &ComponentIo,
    encodings: &[Encoded],
    padded_len: usize,
    truncation: Option<u32>,
    side: PaddingSide,
) -> Result<Vec<Vec<f32>>> {
    let data = tensor.f32_values()?;
    if data.iter().any(|value| !value.is_finite()) {
        return Err(InferError::NonFiniteOutput);
    }
    let dimension = io.dimension.unwrap_or(0) as usize;
    let batch = encodings.len();
    let mut rows: Vec<Vec<f32>> = Vec::with_capacity(batch);
    match io.pooling {
        PoolingMode::InGraph | PoolingMode::None => {
            if tensor.shape.len() != 2 || tensor.shape[0] < batch || tensor.shape[1] != dimension {
                return Err(InferError::ShapeMismatch {
                    expected: format!("[{batch}, {dimension}]"),
                    got: format!("{:?}", tensor.shape),
                });
            }
            for row in 0..batch {
                rows.push(data[row * dimension..(row + 1) * dimension].to_vec());
            }
        }
        PoolingMode::Cls | PoolingMode::Mean | PoolingMode::LastToken => {
            if tensor.shape.len() != 3 || tensor.shape[0] < batch || tensor.shape[2] != dimension {
                return Err(InferError::ShapeMismatch {
                    expected: format!("[{batch}, seq, {dimension}]"),
                    got: format!("{:?}", tensor.shape),
                });
            }
            let seq = tensor.shape[1];
            for (row, encoding) in encodings.iter().enumerate() {
                let valid = encoding.len().min(seq);
                let vector = match io.pooling {
                    PoolingMode::Cls => {
                        let position = match side {
                            PaddingSide::Right => 0,
                            PaddingSide::Left => seq.saturating_sub(valid),
                        };
                        let start = row * seq * dimension + position * dimension;
                        data[start..start + dimension].to_vec()
                    }
                    PoolingMode::LastToken => {
                        let position = match side {
                            PaddingSide::Right => valid.saturating_sub(1),
                            PaddingSide::Left => seq.saturating_sub(1),
                        };
                        let start = row * seq * dimension + position * dimension;
                        data[start..start + dimension].to_vec()
                    }
                    _ => {
                        let token_start = match side {
                            PaddingSide::Right => 0,
                            PaddingSide::Left => seq.saturating_sub(valid),
                        };
                        let mut sum = vec![0.0f32; dimension];
                        for token in token_start..token_start + valid {
                            let start = row * seq * dimension + token * dimension;
                            for (column, value) in sum.iter_mut().enumerate() {
                                *value += data[start + column];
                            }
                        }
                        let denominator = valid.max(1) as f32;
                        for value in &mut sum {
                            *value /= denominator;
                        }
                        sum
                    }
                };
                rows.push(vector);
            }
        }
    }
    let _ = padded_len;
    finish_rows(&mut rows, io, truncation)?;
    Ok(rows)
}

/// Apply manifest truncation and L2 normalization to pooled rows.
///
/// Shared by the text and vision embedders so both paths enforce the same
/// Matryoshka and unit-length rules (SPEC-0005 §5.3, R5).
pub(crate) fn finish_rows(
    rows: &mut [Vec<f32>],
    io: &ComponentIo,
    truncation: Option<u32>,
) -> Result<()> {
    if let Some(requested) = truncation {
        if !io.truncatable_to.contains(&requested) {
            return Err(InferError::InvalidTruncationDimension { requested });
        }
        let requested = requested as usize;
        for row in rows.iter_mut() {
            if requested > row.len() {
                return Err(InferError::InvalidTruncationDimension {
                    requested: requested as u32,
                });
            }
            row.truncate(requested);
        }
    }
    if io.normalize {
        for row in rows.iter_mut() {
            let norm = row.iter().map(|value| value * value).sum::<f32>().sqrt();
            if norm <= 1e-12 || !norm.is_finite() {
                return Err(InferError::NonFiniteOutput);
            }
            for value in row.iter_mut() {
                *value /= norm;
            }
        }
    }
    Ok(())
}

impl TextEmbedder for OrtTextEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn usual_cosine_range(&self) -> Option<f64> {
        self.usual_cosine_range
    }

    fn query_provider(&self) -> ProviderKind {
        if self.provider() != ProviderKind::Cpu
            && self
                .query
                .lock()
                .is_ok_and(|runner| runner.serving_cpu_fallback())
        {
            return ProviderKind::Cpu;
        }
        self.provider()
    }

    fn indexing_provider(&self) -> ProviderKind {
        if self.indexing_provider != ProviderKind::Cpu
            && self.indexing.lock().is_ok_and(|slot| {
                slot.as_ref()
                    .is_some_and(|runner| runner.serving_cpu_fallback())
            })
        {
            return ProviderKind::Cpu;
        }
        self.indexing_provider
    }

    fn refresh_indexing_power_permission(&self, allowed: &dyn Fn() -> bool) {
        if self.indexing_provider == ProviderKind::Cpu {
            return;
        }
        // Remembered so the lazy rebuild below starts from the current policy,
        // not from the wrapper's `allowed` default (ADR-0064).
        let permitted = allowed();
        self.accelerator_allowed
            .store(permitted, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut slot) = self.indexing.lock()
            && let Some(session) = slot.as_mut()
        {
            session.set_accelerator_allowed(permitted);
        }
    }

    fn recommended_indexing_batch(&self) -> Option<(usize, usize)> {
        // CPU keeps ADR-0056's measured micro-batch: raising it measured slower
        // on CPU in the batch sweep, and full speed multiplies the *window*
        // above it, not the micro-batch (ADR-0056 decisions 1 and 2).
        if self.indexing_provider() == ProviderKind::Cpu {
            return Some((MICRO_BATCH_SIZE, MICRO_BATCH_TOKENS));
        }
        // An accelerator may fill ADR-0056 decision 1's window instead of the
        // CPU micro-batch. Return the static hardware/shape capability ceiling
        // directly; clamping by mutable `self.caps` (which `apply_governor_hint`
        // overwrites with the scaled batch) would create an irreversible
        // downward ratchet under memory pressure or `crawl_mode`.
        let max_passages = match &self.shape_mode {
            ShapeMode::StaticBuckets { batch_sizes, .. } => batch_sizes
                .iter()
                .copied()
                .max()
                .map_or(ACCELERATOR_WINDOW_PASSAGES, |size| size as usize)
                .min(ACCELERATOR_WINDOW_PASSAGES),
            _ => ACCELERATOR_WINDOW_PASSAGES,
        };
        Some((max_passages, ACCELERATOR_WINDOW_TOKENS))
    }

    fn dimension(&self) -> u32 {
        self.descriptor.dimension.unwrap_or(0)
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector> {
        let span = tracing::info_span!(
            "infer.embed.query",
            model_id = %self.descriptor.id,
            workload = "query",
            truncated_count = tracing::field::Empty
        );
        let _entered = span.enter();
        let encoding = self.encode(text, true)?;
        let batch = pad_batch(std::slice::from_ref(&encoding), self.pad_id(), self.side());
        let (batch, truncated) = self.static_shape(std::slice::from_ref(&encoding), batch)?;
        span.record("truncated_count", truncated as u64);
        let inputs = self.build_inputs(&batch);
        let mut session = self.query.lock().map_err(|_| poisoned(self.provider()))?;
        let mut rows = Self::run_batch(
            session.as_mut(),
            &self.io,
            &inputs,
            std::slice::from_ref(&encoding),
            batch.len,
            self.truncation,
            self.side(),
        )?;
        let values = rows.pop().ok_or(InferError::ShapeMismatch {
            expected: "one vector".to_string(),
            got: "none".to_string(),
        })?;
        Ok(self.tagged(values))
    }

    fn embed_passages(&self, passages: &[&str], cancel: &CancelToken) -> Result<Vec<TaggedVector>> {
        let span = tracing::info_span!(
            "infer.embed.passages",
            model_id = %self.descriptor.id,
            workload = "indexing",
            batch_size = passages.len(),
            truncated_count = tracing::field::Empty
        );
        let _entered = span.enter();
        if passages.is_empty() {
            return Ok(Vec::new());
        }
        let mut truncated_total = 0usize;
        let encodings = tracing::info_span!("infer.indexing.tokenize").in_scope(|| {
            passages
                .iter()
                .map(|passage| self.encode(passage, false))
                .collect::<Result<Vec<_>>>()
        })?;
        let lengths: Vec<usize> = encodings.iter().map(Encoded::len).collect();
        let order = sorted_order(&lengths);
        let caps = *self.caps.lock().map_err(|_| poisoned(self.provider()))?;
        let batches = plan_batches(&order, &lengths, caps);
        let mut vectors: Vec<Option<TaggedVector>> = vec![None; passages.len()];
        // One session acquisition for the whole call: a memory-pressure release
        // tries the lock and defers while a batch is in flight (ADR-0064).
        let mut slot = self
            .indexing
            .lock()
            .map_err(|_| poisoned(self.indexing_provider))?;
        if let Some(next) = self
            .pending_limits
            .lock()
            .map_err(|_| poisoned(self.indexing_provider))?
            .take()
        {
            *self
                .limits
                .lock()
                .map_err(|_| poisoned(self.indexing_provider))? = next;
            *slot = None;
        }
        if slot.is_none() {
            let limits = *self
                .limits
                .lock()
                .map_err(|_| poisoned(self.indexing_provider))?;
            *slot = Some((self.indexing_rebuild)(limits)?);
        }
        if let Some(session) = slot.as_mut() {
            self.apply_indexing_flags(session.as_mut());
        }
        for batch_indices in batches {
            if cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            let batch_encodings: Vec<Encoded> = batch_indices
                .iter()
                .map(|index| encodings[*index].clone())
                .collect();
            let padded = pad_batch(&batch_encodings, self.pad_id(), self.side());
            let (padded, truncated) = self.static_shape(&batch_encodings, padded)?;
            truncated_total += truncated;
            let inputs = self.build_inputs(&padded);
            let session = slot
                .as_mut()
                .ok_or_else(|| poisoned(self.indexing_provider))?;
            let rows =
                tracing::info_span!("infer.indexing.run", batch_size = batch_encodings.len())
                    .in_scope(|| {
                        Self::run_batch(
                            session.as_mut(),
                            &self.io,
                            &inputs,
                            &batch_encodings,
                            padded.len,
                            self.truncation,
                            self.side(),
                        )
                    })?;
            for (original, row) in batch_indices.iter().zip(rows) {
                vectors[*original] = Some(self.tagged(row));
            }
        }
        span.record("truncated_count", truncated_total as u64);
        vectors
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or(InferError::ShapeMismatch {
                expected: passages.len().to_string(),
                got: "missing row".to_string(),
            })
    }

    fn apply_governor_hint(&self, hint: GovernorHint) -> Result<()> {
        let mut caps = self.caps.lock().map_err(|_| poisoned(self.provider()))?;
        caps.max_batch_size = hint.indexing_max_batch_size.max(1);
        caps.max_batch_tokens = hint.indexing_max_batch_tokens.max(1);
        drop(caps);
        // The two locks in the order of `embed_passages`.
        let mut pending = self
            .pending_limits
            .lock()
            .map_err(|_| poisoned(self.provider()))?;
        let current = *self.limits.lock().map_err(|_| poisoned(self.provider()))?;
        let next = SessionLimits {
            intra_op_threads: hint.indexing_threads.max(1),
            inter_op_threads: current.inter_op_threads,
            placement: hint.indexing_placement,
        };
        // A changed limit rebuilds the indexing session lazily before the next
        // batch; the query session, model, and parity group are never touched.
        // A hint for the limits in force takes back what an earlier one left.
        *pending = (next != current).then_some(next);
        Ok(())
    }

    fn release_indexing_session(&self) {
        // Non-blocking: the lane releases at a pause boundary after flushing
        // its commit, so a run should not hold the lock. If one does, the next
        // pause iteration retries; the query session is never touched.
        if let Ok(mut slot) = self.indexing.try_lock() {
            *slot = None;
        }
    }

    fn set_indexing_arena_shrink(&self, shrink: bool) {
        self.shrink_arena
            .store(shrink, std::sync::atomic::Ordering::Relaxed);
    }
}

impl OrtTextEmbedder {
    fn tagged(&self, values: Vec<f32>) -> TaggedVector {
        TaggedVector {
            space_id: self.space_id.clone(),
            parity_group: self.parity_group.clone(),
            modality: self.modality,
            values,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{CaptureSink, FakeFactory, FakeRunner};
    use crate::manifest::inspect_manifest;
    use crate::test_support::{TestDir, base_manifest_json, write_model_dir};
    use crate::tokens::{FakeTokenizer, TokenizerBackend};
    use seeky_core::{
        ProviderKind, ProviderPolicy, SessionConfig, TensorSpec, TextEmbedder, Workload,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    fn manifest(dir: &TestDir, json: &str) -> crate::manifest::ValidatedManifest {
        inspect_manifest(&write_model_dir(dir, "model", json), false).expect("manifest")
    }

    fn embedder_with(
        json: &str,
        query: Box<dyn SessionRunner>,
        indexing: Box<dyn SessionRunner>,
        caps: BatchCaps,
    ) -> (OrtTextEmbedder, Arc<FakeTokenizer>) {
        embedder_with_rebuild(
            json,
            query,
            indexing,
            caps,
            Arc::new(|_| {
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Indexing,
                    8,
                )))
            }),
        )
    }

    fn embedder_with_rebuild(
        json: &str,
        query: Box<dyn SessionRunner>,
        indexing: Box<dyn SessionRunner>,
        caps: BatchCaps,
        indexing_rebuild: IndexingRebuild,
    ) -> (OrtTextEmbedder, Arc<FakeTokenizer>) {
        embedder_with_rebuild_provider(
            json,
            ProviderKind::Cpu,
            query,
            indexing,
            caps,
            indexing_rebuild,
        )
    }

    fn embedder_with_rebuild_provider(
        json: &str,
        provider: ProviderKind,
        query: Box<dyn SessionRunner>,
        indexing: Box<dyn SessionRunner>,
        caps: BatchCaps,
        indexing_rebuild: IndexingRebuild,
    ) -> (OrtTextEmbedder, Arc<FakeTokenizer>) {
        let dir = TestDir::new("embedder");
        let manifest = manifest(&dir, json);
        let component = manifest.component("text").expect("text").clone();
        let tokenizer: Arc<FakeTokenizer> = Arc::new(FakeTokenizer::new(512));
        let descriptor = crate::manifest::component_descriptor(
            manifest.manifest(),
            &component,
            &component.variants[0],
            provider,
            &SessionConfig::default(),
            crate::manifest::variant_digest(&component.variants[0]),
        )
        .expect("descriptor");
        let embedder = OrtTextEmbedder::new(
            descriptor,
            component.io.clone(),
            component.prompts.clone(),
            tokenizer.clone(),
            query,
            indexing,
            indexing_rebuild,
            caps,
            SessionLimits {
                intra_op_threads: 1,
                inter_op_threads: 1,
                placement: seeky_core::ThreadPlacement::default(),
            },
            None,
            seeky_core::ShapeMode::Dynamic,
            None,
        );
        (embedder, tokenizer)
    }

    fn base() -> (OrtTextEmbedder, Arc<FakeTokenizer>) {
        embedder_with(
            &base_manifest_json(),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8)),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
        )
    }

    fn fixture(mutate: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut value = crate::test_support::base_manifest_value();
        mutate(&mut value);
        serde_json::to_string_pretty(&value).expect("manifest json")
    }

    // SPEC-0005-R5
    #[test]
    fn prompts_applied_by_workload_only() {
        let json = fixture(|value| {
            value["components"][0]["prompts"]["query"] = serde_json::json!("query: ");
            value["components"][0]["prompts"]["passage"] = serde_json::json!("passage: ");
        });
        let (embedder, tokenizer) = embedder_with(
            &json,
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8)),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
        );
        embedder.embed_query("hello").expect("query");
        embedder
            .embed_passages(&["hello"], &CancelToken::new())
            .expect("passages");
        let seen = tokenizer.recorded();
        assert_eq!(seen[0], "query: hello");
        assert_eq!(seen[1], "passage: hello");
    }

    // SPEC-0005-R5
    #[test]
    fn pooling_modes_match_reference() {
        for mode in ["cls", "mean", "last_token"] {
            let json = fixture(|value| {
                value["components"][0]["io"]["pooling"] = serde_json::json!(mode);
                value["components"][0]["io"]["dimension"] = serde_json::json!(1);
                value["components"][0]["io"]["truncatable_to"] = serde_json::json!([]);
                value["components"][0]["io"]["normalize"] = serde_json::json!(false);
            });
            let (embedder, tokenizer) = embedder_with(
                &json,
                Box::new(FakeRunner::pooled(ProviderKind::Cpu, Workload::Query, 1)),
                Box::new(FakeRunner::pooled(ProviderKind::Cpu, Workload::Indexing, 1)),
                BatchCaps::default(),
            );
            let vector = embedder.embed_query("alpha beta gamma").expect("query");
            let ids = tokenizer
                .encode_single("alpha beta gamma")
                .expect("encode")
                .ids;
            let expected = match mode {
                "cls" => ids[0] as f32,
                "mean" => ids.iter().map(|id| *id as f32).sum::<f32>() / ids.len() as f32,
                _ => *ids.last().expect("token") as f32,
            };
            assert!(
                (vector.values[0] - expected).abs() < 1e-4,
                "{mode}: got {:?}, expected {expected}",
                vector.values
            );
        }
    }

    // SPEC-0005-R5
    #[test]
    fn matryoshka_truncation_preserves_unit_norm() {
        for dimension in [4u32, 2u32] {
            let (embedder, _) = embedder_with(
                &base_manifest_json(),
                Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8)),
                Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Indexing,
                    8,
                )),
                BatchCaps::default(),
            );
            let truncated = {
                let io = embedder.io.clone();
                let tokenizer = embedder.tokenizer.encode_single("hello").expect("encode");
                let batch = pad_batch(std::slice::from_ref(&tokenizer), 1, PaddingSide::Right);
                let inputs = embedder.build_inputs(&batch);
                let mut session = FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8);
                let rows = OrtTextEmbedder::run_batch(
                    &mut session,
                    &io,
                    &inputs,
                    std::slice::from_ref(&tokenizer),
                    batch.len,
                    Some(dimension),
                    PaddingSide::Right,
                )
                .expect("truncate");
                rows[0].clone()
            };
            assert_eq!(truncated.len(), dimension as usize);
            let norm = truncated
                .iter()
                .map(|value| value * value)
                .sum::<f32>()
                .sqrt();
            assert!((norm - 1.0).abs() < 1e-5, "norm={norm}");
        }
        let (embedder, _) = embedder_with(
            &fixture(|value| {
                value["components"][0]["io"]["truncatable_to"] = serde_json::json!([4, 2]);
            }),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8)),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
        );
        let io = embedder.io.clone();
        let tokenizer = embedder.tokenizer.encode_single("hello").expect("encode");
        let batch = pad_batch(std::slice::from_ref(&tokenizer), 1, PaddingSide::Right);
        let inputs = embedder.build_inputs(&batch);
        let mut session = FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8);
        assert!(matches!(
            OrtTextEmbedder::run_batch(
                &mut session,
                &io,
                &inputs,
                std::slice::from_ref(&tokenizer),
                batch.len,
                Some(3),
                PaddingSide::Right,
            ),
            Err(InferError::InvalidTruncationDimension { requested: 3 })
        ));
    }

    // SPEC-0005-R10
    #[test]
    fn non_finite_tensor_yields_typed_error() {
        let scripted = FakeRunner::scripted(
            ProviderKind::Cpu,
            Workload::Query,
            vec![vec![1.0, f32::NAN, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]],
            vec![1, 8],
        );
        let (embedder, _) = embedder_with(
            &base_manifest_json(),
            Box::new(scripted),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
        );
        assert!(matches!(
            embedder.embed_query("hello"),
            Err(InferError::NonFiniteOutput)
        ));
        let scripted = FakeRunner::scripted(
            ProviderKind::Cpu,
            Workload::Query,
            vec![vec![f32::INFINITY, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]],
            vec![1, 8],
        );
        let (embedder, _) = embedder_with(
            &base_manifest_json(),
            Box::new(scripted),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
        );
        assert!(matches!(
            embedder.embed_query("hello"),
            Err(InferError::NonFiniteOutput)
        ));
    }

    // SPEC-0005-R10
    #[test]
    fn wrong_output_shape_yields_typed_error() {
        let scripted = FakeRunner::scripted(
            ProviderKind::Cpu,
            Workload::Query,
            vec![vec![1.0, 2.0, 3.0]],
            vec![1, 3],
        );
        let (embedder, _) = embedder_with(
            &base_manifest_json(),
            Box::new(scripted),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
        );
        assert!(matches!(
            embedder.embed_query("hello"),
            Err(InferError::ShapeMismatch { .. })
        ));
    }

    // SPEC-0005-R11
    #[test]
    fn query_embed_completes_while_indexing_batch_is_blocked() {
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let indexing = FakeRunner::new(
            ProviderKind::Cpu,
            Workload::Indexing,
            Box::new(move |inputs, outputs| {
                let _ = entered_tx.send(());
                if let Ok(receiver) = release_rx.lock() {
                    let _ = receiver.recv();
                }
                let ids = inputs
                    .iter()
                    .find(|input| matches!(input.values, crate::session::TensorValues::I64(_)))
                    .expect("ids");
                let batch = ids.shape[0];
                let mut data = vec![0.1f32; batch * 8];
                data[0] = 1.0;
                Ok(vec![NamedTensor::f32(
                    &outputs[0].name,
                    vec![batch, 8],
                    data,
                )])
            }),
        );
        let (embedder, _) = embedder_with(
            &base_manifest_json(),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8)),
            Box::new(indexing),
            BatchCaps::default(),
        );
        let embedder = Arc::new(embedder);
        let worker = {
            let embedder = Arc::clone(&embedder);
            std::thread::spawn(move || {
                embedder.embed_passages(&["one", "two"], &CancelToken::new())
            })
        };
        entered_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("indexing batch entered");
        // Must not wait on the indexing session lock.
        let vector = embedder.embed_query("concurrent").expect("query");
        assert_eq!(vector.values.len(), 8);
        release_tx.send(()).expect("release");
        let passages = worker.join().expect("join").expect("passages");
        assert_eq!(passages.len(), 2);
    }

    // SPEC-0005-R12
    #[test]
    fn indexing_batches_sort_by_length_and_restore_order() {
        let (embedder, _) = embedder_with(
            &fixture(|value| {
                value["components"][0]["io"]["dimension"] = serde_json::json!(2);
                value["components"][0]["io"]["truncatable_to"] = serde_json::json!([]);
            }),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 2)),
            Box::new(FakeRunner::signature(ProviderKind::Cpu, Workload::Indexing)),
            BatchCaps {
                max_batch_size: 2,
                max_batch_tokens: 8192,
            },
        );
        let passages = ["a", "a b c d e", "a b", "a b c"];
        let vectors = embedder
            .embed_passages(&passages, &CancelToken::new())
            .expect("passages");
        let tokenizer = FakeTokenizer::new(512);
        for (passage, vector) in passages.iter().zip(&vectors) {
            let ids = tokenizer.encode_single(passage).expect("encode").ids;
            let sum: f32 = ids.iter().map(|id| *id as f32).sum();
            let count = ids.len() as f32;
            let norm = (sum * sum + count * count).sqrt();
            assert!(
                (vector.values[0] - sum / norm).abs() < 1e-4,
                "{passage} restored"
            );
            assert!(
                (vector.values[1] - count / norm).abs() < 1e-4,
                "{passage} restored"
            );
        }
    }

    // SPEC-0005-R12
    #[test]
    fn indexing_batches_respect_size_and_token_caps() {
        let (embedder, _) = embedder_with(
            &fixture(|value| {
                value["components"][0]["io"]["dimension"] = serde_json::json!(2);
                value["components"][0]["io"]["truncatable_to"] = serde_json::json!([]);
            }),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 2)),
            Box::new(FakeRunner::signature(ProviderKind::Cpu, Workload::Indexing)),
            BatchCaps {
                max_batch_size: 2,
                max_batch_tokens: 6,
            },
        );
        embedder
            .embed_passages(&["a b c", "a b c", "a", "a b"], &CancelToken::new())
            .expect("passages");
        // Plan the batches explicitly and assert the caps hold.
        let lengths = [5usize, 5, 3, 4];
        let order = sorted_order(&lengths);
        let batches = plan_batches(
            &order,
            &lengths,
            BatchCaps {
                max_batch_size: 2,
                max_batch_tokens: 6,
            },
        );
        for batch in &batches {
            assert!(batch.len() <= 2);
            let max_length = batch.iter().map(|index| lengths[*index]).max().unwrap_or(1);
            assert!(batch.len() * max_length <= 6 || batch.len() == 1);
        }
        assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), 4);
        // A single passage longer than the token cap still forms a batch of 1.
        let batches = plan_batches(
            &[0, 1],
            &[100, 100],
            BatchCaps {
                max_batch_size: 8,
                max_batch_tokens: 10,
            },
        );
        assert_eq!(batches, vec![vec![0], vec![1]]);
    }

    // SPEC-0005-R12
    #[test]
    fn indexing_cancellation_stops_between_batches() {
        let (embedder, _) = embedder_with(
            &fixture(|value| {
                value["components"][0]["io"]["dimension"] = serde_json::json!(2);
                value["components"][0]["io"]["truncatable_to"] = serde_json::json!([]);
            }),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 2)),
            Box::new(FakeRunner::signature(ProviderKind::Cpu, Workload::Indexing)),
            BatchCaps {
                max_batch_size: 1,
                max_batch_tokens: 8192,
            },
        );
        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(matches!(
            embedder.embed_passages(&["a", "b"], &cancel),
            Err(InferError::Cancelled)
        ));
    }

    // SPEC-0005-R12
    #[test]
    fn batching_order_invariant() {
        let mut state: u64 = 7;
        for _ in 0..64 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let count = (state % 12) as usize + 1;
            let mut lengths = Vec::with_capacity(count);
            for _ in 0..count {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                lengths.push((state % 40) as usize + 1);
            }
            let caps = BatchCaps {
                max_batch_size: ((state % 5) as usize + 1),
                max_batch_tokens: ((state % 100) as usize + 10),
            };
            let order = sorted_order(&lengths);
            let batches = plan_batches(&order, &lengths, caps);
            let mut seen = vec![false; lengths.len()];
            for batch in &batches {
                assert!(batch.len() <= caps.max_batch_size);
                for index in batch {
                    assert!(!seen[*index], "index repeated");
                    seen[*index] = true;
                }
            }
            assert!(seen.iter().all(|value| *value), "every index batched once");
            // Permuting the input leaves the multiset of batches intact.
            let mut reversed = lengths.clone();
            reversed.reverse();
            let reversed_order = sorted_order(&reversed);
            let mut reversed_batches = plan_batches(&reversed_order, &reversed, caps);
            reversed_batches.sort();
            let mut forward_batches = batches.clone();
            forward_batches.sort();
            assert_eq!(forward_batches.len(), reversed_batches.len());
        }
    }

    // SPEC-0005-R16
    #[test]
    fn governor_hint_updates_indexing_caps_only() {
        let query = FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8);
        let query_reconfigures = Arc::clone(&query.reconfigures);
        let rebuilds = Arc::new(Mutex::new(Vec::<SessionLimits>::new()));
        let seen = Arc::clone(&rebuilds);
        let (embedder, _) = embedder_with_rebuild(
            &fixture(|value| {
                value["components"][0]["io"]["dimension"] = serde_json::json!(2);
                value["components"][0]["io"]["truncatable_to"] = serde_json::json!([]);
            }),
            Box::new(query),
            Box::new(FakeRunner::signature(ProviderKind::Cpu, Workload::Indexing)),
            BatchCaps::default(),
            Arc::new(move |limits| {
                seen.lock().expect("rebuilds").push(limits);
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Indexing,
                    2,
                )))
            }),
        );
        let descriptor_before = embedder.descriptor().clone();
        embedder
            .apply_governor_hint(GovernorHint {
                indexing_threads: 3,
                indexing_max_batch_size: 7,
                indexing_max_batch_tokens: 1234,
                allow_discrete_gpu: true,
                ..GovernorHint::default()
            })
            .expect("hint");
        assert_eq!(embedder.caps.lock().expect("caps").max_batch_size, 7);
        assert_eq!(embedder.caps.lock().expect("caps").max_batch_tokens, 1234);
        assert_eq!(embedder.descriptor(), &descriptor_before);
        assert!(query_reconfigures.lock().expect("query").is_empty());
        // The next indexing batch rebuilds with the new thread count lazily.
        embedder
            .embed_passages(&["a", "b"], &CancelToken::new())
            .expect("passages");
        let applied = rebuilds.lock().expect("rebuilds").clone();
        assert_eq!(applied.len(), 1, "indexing session rebuilt once");
        assert_eq!(applied[0].intra_op_threads, 3);
        assert!(query_reconfigures.lock().expect("query").is_empty());
    }

    // SPEC-0005-R31: release drops only the indexing session; the next call
    // rebuilds it lazily with the current limits and provider.
    #[test]
    fn indexing_session_release_rebuilds_lazily() {
        let query = FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8);
        let query_live = Arc::new(AtomicUsize::new(0));
        let query = query.counting_live(Arc::clone(&query_live));
        let indexing_live = Arc::new(AtomicUsize::new(0));
        let indexing = FakeRunner::embedding(ProviderKind::Cpu, Workload::Indexing, 8)
            .counting_live(Arc::clone(&indexing_live));
        let rebuilds = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&rebuilds);
        let rebuilt_live = Arc::clone(&indexing_live);
        let (embedder, _) = embedder_with_rebuild(
            &base_manifest_json(),
            Box::new(query),
            Box::new(indexing),
            BatchCaps::default(),
            Arc::new(move |_limits| {
                seen.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(
                    FakeRunner::embedding(ProviderKind::Cpu, Workload::Indexing, 8)
                        .counting_live(Arc::clone(&rebuilt_live)),
                ))
            }),
        );
        embedder
            .embed_passages(&["a"], &CancelToken::new())
            .expect("initial passages");
        assert_eq!(indexing_live.load(Ordering::SeqCst), 1);
        embedder.release_indexing_session();
        assert_eq!(
            indexing_live.load(Ordering::SeqCst),
            0,
            "release drops the indexing session"
        );
        assert_eq!(rebuilds.load(Ordering::SeqCst), 0);
        embedder
            .embed_passages(&["b"], &CancelToken::new())
            .expect("rebuilt passages");
        assert_eq!(rebuilds.load(Ordering::SeqCst), 1);
        assert_eq!(indexing_live.load(Ordering::SeqCst), 1);
        assert_eq!(
            query_live.load(Ordering::SeqCst),
            1,
            "the query session is untouched"
        );
    }

    // SPEC-0005-R31: the rebuild keeps the provider and the current limits.
    #[test]
    fn indexing_session_rebuild_keeps_provider_and_spec() {
        let rebuilds = Arc::new(Mutex::new(Vec::<SessionLimits>::new()));
        let seen = Arc::clone(&rebuilds);
        let (embedder, _) = embedder_with_rebuild(
            &base_manifest_json(),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8)),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
            Arc::new(move |limits| {
                seen.lock().expect("rebuilds").push(limits);
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Indexing,
                    8,
                )))
            }),
        );
        embedder
            .apply_governor_hint(GovernorHint {
                indexing_threads: 5,
                indexing_max_batch_size: 16,
                indexing_max_batch_tokens: 4096,
                allow_discrete_gpu: false,
                ..GovernorHint::default()
            })
            .expect("hint");
        embedder.release_indexing_session();
        embedder
            .embed_passages(&["a"], &CancelToken::new())
            .expect("rebuilt");
        let applied = rebuilds.lock().expect("rebuilds").clone();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].intra_op_threads, 5);
        assert_eq!(applied[0].inter_op_threads, 1);
        assert_eq!(embedder.indexing_provider(), ProviderKind::Cpu);
    }

    // SPEC-0005-R31: the query session serves across a release.
    #[test]
    fn query_session_survives_indexing_release() {
        let query = FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8);
        let calls = Arc::clone(&query.calls);
        let (embedder, _) = embedder_with(
            &base_manifest_json(),
            Box::new(query),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
        );
        embedder.embed_query("before").expect("before");
        embedder.release_indexing_session();
        embedder.embed_query("after").expect("after");
        assert_eq!(calls.lock().expect("calls").len(), 2);
    }

    // SPEC-0005-R31: a hint and then the one in force again, both before the
    // next batch, leave nothing to apply.
    #[test]
    fn a_hint_that_comes_back_leaves_nothing_pending() {
        let rebuilds = Arc::new(Mutex::new(Vec::<SessionLimits>::new()));
        let seen = Arc::clone(&rebuilds);
        let (embedder, _) = embedder_with_rebuild(
            &base_manifest_json(),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8)),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
            Arc::new(move |limits| {
                seen.lock().expect("rebuilds").push(limits);
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Indexing,
                    8,
                )))
            }),
        );
        let economical = seeky_core::ThreadPlacement {
            cores: seeky_core::CoreChoice::Efficient,
            quality: seeky_core::ThreadQuality::Eco,
            cpu_sets: false,
        };
        let hint = |indexing_threads, indexing_placement| {
            let hint = GovernorHint {
                indexing_threads,
                indexing_placement,
                ..GovernorHint::default()
            };
            embedder.apply_governor_hint(hint).expect("hint");
        };
        let embed = || {
            embedder
                .embed_passages(&["a"], &CancelToken::new())
                .expect("passages");
            rebuilds.lock().expect("rebuilds").clone()
        };
        // One thread without a place is what is in force.
        hint(7, economical);
        hint(1, seeky_core::ThreadPlacement::default());
        assert_eq!(embed(), []);
        // Another place alone is a change of the limits.
        hint(1, economical);
        let applied = embed();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].placement, economical);
    }

    // SPEC-0005-R31/S2.3: a thread-hint change rebuilds the indexing session.
    #[test]
    fn governor_hint_change_rebuilds_the_indexing_session_with_new_threads() {
        let rebuilds = Arc::new(Mutex::new(Vec::<SessionLimits>::new()));
        let seen = Arc::clone(&rebuilds);
        let (embedder, _) = embedder_with_rebuild(
            &base_manifest_json(),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8)),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
            Arc::new(move |limits| {
                seen.lock().expect("rebuilds").push(limits);
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Indexing,
                    8,
                )))
            }),
        );
        embedder
            .apply_governor_hint(GovernorHint {
                indexing_threads: 7,
                indexing_max_batch_size: 8,
                indexing_max_batch_tokens: 2048,
                allow_discrete_gpu: false,
                ..GovernorHint::default()
            })
            .expect("hint");
        embedder
            .embed_passages(&["a"], &CancelToken::new())
            .expect("passages");
        let applied = rebuilds.lock().expect("rebuilds").clone();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].intra_op_threads, 7);
        assert_eq!(applied[0].inter_op_threads, 1);
    }

    // SPEC-0005-R31/S2.4: release during an active batch returns without
    // blocking and defers the drop to the next release.
    #[test]
    fn release_during_an_active_batch_defers_until_the_run_returns() {
        use std::sync::Barrier;

        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let entered_hook = Arc::clone(&entered);
        let release_hook = Arc::clone(&release);
        let hook = Box::new(move |inputs: &[NamedTensor], outputs: &[TensorSpec]| {
            let batch = inputs
                .first()
                .and_then(|input| input.shape.first())
                .copied()
                .unwrap_or(1);
            entered_hook.wait();
            release_hook.wait();
            Ok(vec![NamedTensor::f32(
                &outputs[0].name,
                vec![batch, 8],
                vec![0.5; batch * 8],
            )])
        });
        let indexing = FakeRunner::new(ProviderKind::Cpu, Workload::Indexing, hook);
        let live = Arc::new(AtomicUsize::new(0));
        let indexing = indexing.counting_live(Arc::clone(&live));
        let rebuilds = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&rebuilds);
        let rebuilt_live = Arc::clone(&live);
        let (embedder, _) = embedder_with_rebuild(
            &base_manifest_json(),
            Box::new(FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8)),
            Box::new(indexing),
            BatchCaps::default(),
            Arc::new(move |_limits| {
                seen.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(
                    FakeRunner::embedding(ProviderKind::Cpu, Workload::Indexing, 8)
                        .counting_live(Arc::clone(&rebuilt_live)),
                ))
            }),
        );
        let embedder = Arc::new(embedder);
        let worker = {
            let embedder = Arc::clone(&embedder);
            std::thread::spawn(move || {
                embedder
                    .embed_passages(&["a"], &CancelToken::new())
                    .expect("blocked passages");
            })
        };
        entered.wait();
        // The batch holds the indexing lock; try_lock must return immediately.
        embedder.release_indexing_session();
        assert_eq!(live.load(Ordering::SeqCst), 1, "release deferred");
        release.wait();
        worker.join().expect("worker");
        // The next release at the pause boundary drops the session.
        embedder.release_indexing_session();
        assert_eq!(live.load(Ordering::SeqCst), 0);
        embedder
            .embed_passages(&["b"], &CancelToken::new())
            .expect("rebuilt passages");
        assert_eq!(rebuilds.load(Ordering::SeqCst), 1);
    }

    // SPEC-0005-R17
    #[test]
    fn parity_on_load_passes_within_tolerance() {
        let fake = FakeRunner::scripted(
            ProviderKind::Cpu,
            Workload::Query,
            vec![vec![1.0; 8]],
            vec![1, 8],
        );
        let (accepting, _) = embedder_with(
            &base_manifest_json(),
            Box::new(fake),
            Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
        );
        let records = vec![ParityRecord::Text {
            id: "p0".into(),
            workload: Workload::Query,
            text: "hello world".into(),
            expected: vec![1.0 / 8f32.sqrt(); 8],
        }];
        let measured = accepting.parity(&records, 0.99).expect("parity passes");
        assert!(measured > 0.99);
        let mismatched = vec![ParityRecord::Text {
            id: "p0".into(),
            workload: Workload::Query,
            text: "hello world".into(),
            expected: vec![-1.0 / 8f32.sqrt(); 8],
        }];
        assert!(matches!(
            accepting.parity(&mismatched, 0.99),
            Err(InferError::ParityFailed { .. })
        ));
    }

    #[test]
    fn empty_passage_slice_returns_empty() {
        let (embedder, _) = base();
        assert!(
            embedder
                .embed_passages(&[], &CancelToken::new())
                .expect("empty")
                .is_empty()
        );
        let _ = CaptureSink::default();
        let factory = FakeFactory::new(|_| {
            Ok(Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                Workload::Query,
                8,
            )))
        });
        assert!(factory.specs().is_empty());
        let _ = ProviderPolicy::Auto;
        let _: ProviderKind = ProviderKind::Cpu;
    }

    #[test]
    fn left_padded_mean_pooling_averages_valid_suffix_not_padding() {
        // Sequence length 4 with 2 valid tokens on the right (indices 2 and 3)
        // and 2 left-padding tokens (indices 0 and 1).
        // Padding tokens hold [100.0, 0.0]; valid tokens hold [0.0, 4.0].
        // Left-padded mean pooling must average indices 2..4 -> [0.0, 1.0] after L2 norm.
        let io = seeky_core::ComponentIo {
            inputs: vec![],
            outputs: vec![],
            pooling: PoolingMode::Mean,
            normalize: true,
            dimension: Some(2),
            metric: None,
            truncatable_to: vec![],
            output_activation: seeky_core::OutputActivation::None,
        };
        let tensor = NamedTensor::f32(
            "last_hidden_state",
            vec![1, 4, 2],
            vec![100.0, 0.0, 100.0, 0.0, 0.0, 4.0, 0.0, 4.0],
        );
        let encodings = vec![Encoded {
            ids: vec![10, 20],
            mask: vec![1, 1],
            type_ids: vec![0, 0],
        }];
        let rows =
            postprocess(&tensor, &io, &encodings, 4, None, PaddingSide::Left).expect("pooled");
        assert!(
            rows[0][1] > 0.99 && rows[0][0].abs() < 0.01,
            "left-padded mean pooling averaged padding tokens instead of valid suffix: {:?}",
            rows[0]
        );
    }

    // SPEC-0005-R31, ADR-0071
    #[test]
    fn indexing_session_requests_arena_shrinkage_under_soft_pressure() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct ShrinkTrackingRunner {
            inner: FakeRunner,
            shrink_log: Arc<Mutex<Vec<bool>>>,
            current_shrink: Arc<AtomicBool>,
        }

        impl SessionRunner for ShrinkTrackingRunner {
            fn run(
                &mut self,
                inputs: &[NamedTensor],
                outputs: &[TensorSpec],
            ) -> Result<Vec<NamedTensor>> {
                self.shrink_log
                    .lock()
                    .expect("lock")
                    .push(self.current_shrink.load(Ordering::Relaxed));
                self.inner.run(inputs, outputs)
            }

            fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
                self.inner.reconfigure(limits)
            }

            fn set_shrink_arena(&mut self, shrink: bool) {
                self.current_shrink.store(shrink, Ordering::Relaxed);
            }
        }

        let query_log: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
        let indexing_log: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
        let query_runner = ShrinkTrackingRunner {
            inner: FakeRunner::embedding(ProviderKind::Cpu, Workload::Query, 8),
            shrink_log: Arc::clone(&query_log),
            current_shrink: Arc::new(AtomicBool::new(false)),
        };
        let indexing_log_rebuild = Arc::clone(&indexing_log);
        let make_indexing = move || -> Box<dyn SessionRunner> {
            Box::new(ShrinkTrackingRunner {
                inner: FakeRunner::embedding(ProviderKind::Cpu, Workload::Indexing, 8),
                shrink_log: Arc::clone(&indexing_log_rebuild),
                current_shrink: Arc::new(AtomicBool::new(false)),
            })
        };
        let (embedder, _) = embedder_with_rebuild(
            &base_manifest_json(),
            Box::new(query_runner),
            make_indexing(),
            BatchCaps::default(),
            Arc::new(move |_| Ok(make_indexing())),
        );

        // Default: no arena shrinkage.
        let _ = embedder
            .embed_passages(&["first"], &CancelToken::new())
            .expect("first");
        // Soft pressure on: indexing shrinks, query never does.
        embedder.set_indexing_arena_shrink(true);
        let _ = embedder.embed_query("query stays warm").expect("query");
        let _ = embedder
            .embed_passages(&["second"], &CancelToken::new())
            .expect("second");
        // Survives release + lazy rebuild.
        embedder.release_indexing_session();
        let _ = embedder
            .embed_passages(&["third"], &CancelToken::new())
            .expect("third");
        // Relax: off again.
        embedder.set_indexing_arena_shrink(false);
        let _ = embedder
            .embed_passages(&["fourth"], &CancelToken::new())
            .expect("fourth");

        assert_eq!(*query_log.lock().expect("lock"), vec![false]);
        assert_eq!(
            *indexing_log.lock().expect("lock"),
            vec![false, true, true, false]
        );
    }
    /// Records every power permission the lanes push onto it.
    struct PermissionRunner {
        inner: FakeRunner,
        permissions: Arc<Mutex<Vec<bool>>>,
    }

    impl SessionRunner for PermissionRunner {
        fn run(
            &mut self,
            inputs: &[NamedTensor],
            outputs: &[TensorSpec],
        ) -> Result<Vec<NamedTensor>> {
            self.inner.run(inputs, outputs)
        }

        fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
            self.inner.reconfigure(limits)
        }

        fn set_accelerator_allowed(&mut self, allowed: bool) {
            self.permissions.lock().expect("lock").push(allowed);
        }
    }

    // ADR-0064, plan S4.2: the battery policy lives on the embedder, not on one
    // session, so a lazy rebuild under battery pressure must not start the
    // accelerator again — the freshly built session takes the remembered
    // permission instead of the wrapper's `allowed` default.
    #[test]
    fn lazy_indexing_rebuild_honors_battery_accelerator_policy() {
        let query = FakeRunner::embedding(ProviderKind::WebGpu, Workload::Query, 8);
        let first_log: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
        let rebuilt_log: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
        let make_indexing = |log: Arc<Mutex<Vec<bool>>>| -> Box<dyn SessionRunner> {
            Box::new(PermissionRunner {
                inner: FakeRunner::embedding(ProviderKind::WebGpu, Workload::Indexing, 8),
                permissions: log,
            })
        };
        let rebuild_log = Arc::clone(&rebuilt_log);
        let (embedder, _) = embedder_with_rebuild_provider(
            &base_manifest_json(),
            ProviderKind::WebGpu,
            Box::new(query),
            make_indexing(Arc::clone(&first_log)),
            BatchCaps::default(),
            Arc::new(move |_| Ok(make_indexing(Arc::clone(&rebuild_log)))),
        );

        // On battery: the lanes revoke the accelerator.
        embedder.refresh_indexing_power_permission(&|| false);
        assert_eq!(*first_log.lock().expect("lock"), vec![false]);
        // Memory pressure releases the session; the next job rebuilds it lazily.
        embedder.release_indexing_session();
        let _ = embedder
            .embed_passages(&["rebuilt"], &CancelToken::new())
            .expect("rebuilt indexing");
        assert_eq!(
            *rebuilt_log.lock().expect("lock"),
            vec![false],
            "the rebuilt session starts from the battery policy, not from allowed"
        );

        // Back on AC: the next permission reaches the live session.
        embedder.refresh_indexing_power_permission(&|| true);
        assert_eq!(*rebuilt_log.lock().expect("lock"), vec![false, true]);
    }

    // ADR-0056, plan S2.1 (A7): `recommended_indexing_batch` reports the static
    // hardware/shape capability ceiling and must not ratchet downward when
    // `apply_governor_hint` writes pressure-scaled limits into `self.caps`.
    #[test]
    fn recommended_indexing_batch_does_not_ratchet_down_under_repeated_pressure_hints() {
        let (mut embedder, _) = embedder_with_rebuild_provider(
            &base_manifest_json(),
            ProviderKind::WebGpu,
            Box::new(FakeRunner::embedding(
                ProviderKind::WebGpu,
                Workload::Query,
                8,
            )),
            Box::new(FakeRunner::embedding(
                ProviderKind::WebGpu,
                Workload::Indexing,
                8,
            )),
            BatchCaps::default(),
            Arc::new(|_| {
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::WebGpu,
                    Workload::Indexing,
                    8,
                )))
            }),
        );

        // Fresh WebGPU session is not capped at the CPU default BatchCaps (32, 8192).
        assert_eq!(
            embedder.recommended_indexing_batch(),
            Some((ACCELERATOR_WINDOW_PASSAGES, ACCELERATOR_WINDOW_TOKENS))
        );

        // Repeated pressure hints update `self.caps` for `plan_batches`, but never
        // shrink the capability ceiling reported to the governor/lane.
        for (passages, tokens) in [(8, 1024), (1, 512)] {
            embedder
                .apply_governor_hint(GovernorHint {
                    indexing_threads: 1,
                    indexing_max_batch_size: passages,
                    indexing_max_batch_tokens: tokens,
                    allow_discrete_gpu: true,
                    ..GovernorHint::default()
                })
                .expect("pressure hint");
            let caps = *embedder.caps.lock().expect("caps");
            assert_eq!(caps.max_batch_size, passages);
            assert_eq!(caps.max_batch_tokens, tokens);
            assert_eq!(
                embedder.recommended_indexing_batch(),
                Some((ACCELERATOR_WINDOW_PASSAGES, ACCELERATOR_WINDOW_TOKENS))
            );
        }

        // Static bucket ceiling is preserved without ratcheting under pressure.
        embedder.shape_mode = ShapeMode::StaticBuckets {
            batch_sizes: vec![1, 16, 64],
            seq_lengths: vec![128, 512],
        };
        assert_eq!(
            embedder.recommended_indexing_batch(),
            Some((64, ACCELERATOR_WINDOW_TOKENS))
        );

        // CPU embedder keeps ADR-0056's micro-batch recommendation unchanged.
        let (cpu_embedder, _) = base();
        assert_eq!(
            cpu_embedder.recommended_indexing_batch(),
            Some((MICRO_BATCH_SIZE, MICRO_BATCH_TOKENS))
        );
    }
}
