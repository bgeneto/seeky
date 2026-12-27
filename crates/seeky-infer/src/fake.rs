//! Deterministic test doubles: fake session runners, factories, and event sinks.
//!
//! Test-only (`#[cfg(test)]`). Every WP-2.1 requirement is exercised through
//! these doubles, so `cargo test --workspace` never needs ONNX Runtime.

use crate::Result;
use crate::session::{NamedTensor, SessionFactory, SessionLimits, SessionRunner, SessionSpec};
use seeky_core::{InferError, InferEvent, InferEventSink, ProviderKind, TensorDtype, TensorSpec};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Hook = Box<dyn FnMut(&[NamedTensor], &[TensorSpec]) -> Result<Vec<NamedTensor>> + Send>;
type CreateFn = Box<dyn Fn(&SessionSpec) -> Result<Box<dyn SessionRunner>> + Send + Sync>;

/// One fake session. Records every call and reconfigure request.
pub(crate) struct FakeRunner {
    provider: ProviderKind,
    hook: Mutex<Hook>,
    pub(crate) calls: Arc<Mutex<Vec<Vec<NamedTensor>>>>,
    pub(crate) reconfigures: Arc<Mutex<Vec<SessionLimits>>>,
    limits: SessionLimits,
    live: Option<Arc<AtomicUsize>>,
}

impl Drop for FakeRunner {
    fn drop(&mut self) {
        if let Some(live) = &self.live {
            live.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl FakeRunner {
    pub(crate) fn new(provider: ProviderKind, _workload: seeky_core::Workload, hook: Hook) -> Self {
        Self {
            provider,
            hook: Mutex::new(hook),
            calls: Arc::new(Mutex::new(Vec::new())),
            reconfigures: Arc::new(Mutex::new(Vec::new())),
            limits: SessionLimits {
                intra_op_threads: 1,
                inter_op_threads: 1,
                placement: seeky_core::ThreadPlacement::default(),
            },
            live: None,
        }
    }

    /// Count this runner in `live` until it is dropped.
    pub(crate) fn counting_live(mut self, live: Arc<AtomicUsize>) -> Self {
        live.fetch_add(1, Ordering::SeqCst);
        self.live = Some(live);
        self
    }

    /// Rank-2 `[batch, dimension]` embeddings derived deterministically from
    /// the token ids, so prompt changes are observable.
    pub(crate) fn embedding(
        provider: ProviderKind,
        workload: seeky_core::Workload,
        dimension: usize,
    ) -> Self {
        Self::new(
            provider,
            workload,
            Box::new(move |inputs, outputs| {
                let ids = first_i64(inputs)?;
                let batch = ids.shape.first().copied().unwrap_or(1);
                let mut data = Vec::with_capacity(batch * dimension);
                for row in 0..batch {
                    let sum: i64 = sum_row(ids, row);
                    for column in 0..dimension {
                        let value = ((sum % 97) as f32 + column as f32) / 97.0;
                        data.push(value);
                    }
                }
                Ok(vec![f32_output(&outputs[0], vec![batch, dimension], data)])
            }),
        )
    }

    /// Rank-3 `[batch, seq, dimension]` hidden states for pooling tests.
    pub(crate) fn pooled(
        provider: ProviderKind,
        workload: seeky_core::Workload,
        dimension: usize,
    ) -> Self {
        Self::new(
            provider,
            workload,
            Box::new(move |inputs, outputs| {
                let ids = first_i64(inputs)?;
                let batch = ids.shape.first().copied().unwrap_or(1);
                let seq = ids.shape.get(1).copied().unwrap_or(1);
                let mut data = Vec::with_capacity(batch * seq * dimension);
                for row in 0..batch {
                    for token in 0..seq {
                        let token_id = row_value(ids, row, token) as f32;
                        for column in 0..dimension {
                            data.push(token_id + column as f32 * 0.5 + row as f32 * 1000.0);
                        }
                    }
                }
                Ok(vec![f32_output(
                    &outputs[0],
                    vec![batch, seq, dimension],
                    data,
                )])
            }),
        )
    }

    /// Rank-2 `[batch, dimension]` image embeddings derived deterministically
    /// from the pixel tensor, so a preprocessing change is observable.
    pub(crate) fn vision(
        provider: ProviderKind,
        workload: seeky_core::Workload,
        dimension: usize,
    ) -> Self {
        Self::new(
            provider,
            workload,
            Box::new(move |inputs, outputs| {
                let pixels = inputs
                    .iter()
                    .find(|input| matches!(input.values, crate::session::TensorValues::F32(_)))
                    .ok_or(InferError::ShapeMismatch {
                        expected: "pixel_values".to_string(),
                        got: "none".to_string(),
                    })?;
                let values = pixels.f32_values()?;
                let batch = pixels.shape.first().copied().unwrap_or(1).max(1);
                if values.len() % batch != 0 {
                    return Err(InferError::ShapeMismatch {
                        expected: "divisible pixel batch".to_string(),
                        got: format!("{} over {batch}", values.len()),
                    });
                }
                let per_image = values.len() / batch;
                let mut data = Vec::with_capacity(batch * dimension);
                for row in 0..batch {
                    let sum: f32 = values[row * per_image..(row + 1) * per_image].iter().sum();
                    for column in 0..dimension {
                        data.push((sum % 97.0) / 97.0 + column as f32 / 97.0);
                    }
                }
                Ok(vec![f32_output(&outputs[0], vec![batch, dimension], data)])
            }),
        )
    }

    /// Reranker logits in `(0, 1)`, one per pair.
    pub(crate) fn logits(provider: ProviderKind, workload: seeky_core::Workload) -> Self {
        Self::new(
            provider,
            workload,
            Box::new(|inputs, outputs| {
                let ids = first_i64(inputs)?;
                let batch = ids.shape.first().copied().unwrap_or(1);
                let data: Vec<f32> = (0..batch)
                    .map(|row| {
                        let sum = sum_row(ids, row).unsigned_abs() as f32;
                        0.25 + (sum % 50.0) / 100.0
                    })
                    .collect();
                Ok(vec![f32_output(&outputs[0], vec![batch, 1], data)])
            }),
        )
    }

    /// Sparse logits `[batch, vocab]` with a few positive terms per row.
    pub(crate) fn sparse(
        provider: ProviderKind,
        workload: seeky_core::Workload,
        vocab: usize,
    ) -> Self {
        Self::new(
            provider,
            workload,
            Box::new(move |inputs, outputs| {
                let ids = first_i64(inputs)?;
                let batch = ids.shape.first().copied().unwrap_or(1);
                let mut data = vec![0.0f32; batch * vocab];
                let seq = ids.shape.get(1).copied().unwrap_or(1);
                for row in 0..batch {
                    for token in 0..seq {
                        let id = row_value(ids, row, token).unsigned_abs() as usize;
                        let bucket = id % vocab;
                        let current = data[row * vocab + bucket];
                        data[row * vocab + bucket] =
                            if current == 0.0 { 0.5 } else { current + 0.25 };
                    }
                }
                Ok(vec![f32_output(&outputs[0], vec![batch, vocab], data)])
            }),
        )
    }

    /// `[sum_of_ids, token_count]` per row (mask-aware), for order tests.
    pub(crate) fn signature(provider: ProviderKind, workload: seeky_core::Workload) -> Self {
        Self::new(
            provider,
            workload,
            Box::new(|inputs, outputs| {
                let ids = first_i64(inputs)?;
                let mask = inputs
                    .iter()
                    .find(|input| input.name.contains("mask"))
                    .and_then(|tensor| match &tensor.values {
                        crate::session::TensorValues::I64(values) => Some(values.clone()),
                        _ => None,
                    });
                let batch = ids.shape.first().copied().unwrap_or(1);
                let seq = ids.shape.get(1).copied().unwrap_or(1);
                let mut data = Vec::with_capacity(batch * 2);
                for row in 0..batch {
                    let mut sum = 0i64;
                    let mut count = 0i64;
                    for token in 0..seq {
                        let keep = mask
                            .as_ref()
                            .and_then(|mask| mask.get(row * seq + token))
                            .is_none_or(|value| *value != 0);
                        if keep {
                            sum += row_value(ids, row, token);
                            count += 1;
                        }
                    }
                    data.push(sum as f32);
                    data.push(count as f32);
                }
                Ok(vec![f32_output(&outputs[0], vec![batch, 2], data)])
            }),
        )
    }

    /// Scripted outputs, one per call; the last entry repeats.
    pub(crate) fn scripted(
        provider: ProviderKind,
        workload: seeky_core::Workload,
        script: Vec<Vec<f32>>,
        shape: Vec<usize>,
    ) -> Self {
        let mut index = 0usize;
        Self::new(
            provider,
            workload,
            Box::new(move |_inputs, outputs| {
                let values = script
                    .get(index)
                    .or_else(|| script.last())
                    .cloned()
                    .unwrap_or_default();
                index += 1;
                Ok(vec![f32_output(&outputs[0], shape.clone(), values)])
            }),
        )
    }
}

fn first_i64(inputs: &[NamedTensor]) -> Result<&NamedTensor> {
    inputs
        .iter()
        .find(|input| matches!(input.values, crate::session::TensorValues::I64(_)))
        .ok_or(InferError::ShapeMismatch {
            expected: "i64 input".to_string(),
            got: "none".to_string(),
        })
}

fn sum_row(tensor: &NamedTensor, row: usize) -> i64 {
    let seq = tensor.shape.get(1).copied().unwrap_or(1);
    (0..seq).map(|token| row_value(tensor, row, token)).sum()
}

fn row_value(tensor: &NamedTensor, row: usize, column: usize) -> i64 {
    match &tensor.values {
        crate::session::TensorValues::I64(values) => {
            let width = tensor.shape.get(1).copied().unwrap_or(1);
            values.get(row * width + column).copied().unwrap_or(0)
        }
        _ => 0,
    }
}

fn f32_output(spec: &TensorSpec, shape: Vec<usize>, values: Vec<f32>) -> NamedTensor {
    NamedTensor {
        name: spec.name.clone(),
        dtype: TensorDtype::F32,
        shape,
        values: crate::session::TensorValues::F32(values),
    }
}

impl SessionRunner for FakeRunner {
    fn run(&mut self, inputs: &[NamedTensor], outputs: &[TensorSpec]) -> Result<Vec<NamedTensor>> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(inputs.to_vec());
        }
        let mut hook = self.hook.lock().map_err(|_| InferError::Runtime {
            provider: self.provider,
            code: 1,
        })?;
        hook(inputs, outputs)
    }

    fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
        if let Ok(mut reconfigures) = self.reconfigures.lock() {
            reconfigures.push(limits);
        }
        self.limits = limits;
        Ok(())
    }
}

/// Factory closure wrapper with handles for the runners it created.
pub(crate) struct FakeFactory {
    create: CreateFn,
    pub(crate) specs: Arc<Mutex<Vec<SessionSpec>>>,
}

impl FakeFactory {
    pub(crate) fn new(
        create: impl Fn(&SessionSpec) -> Result<Box<dyn SessionRunner>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            create: Box::new(create),
            specs: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(crate) fn specs(&self) -> Vec<SessionSpec> {
        self.specs
            .lock()
            .map(|specs| specs.clone())
            .unwrap_or_default()
    }
}

impl SessionFactory for FakeFactory {
    fn create(&self, spec: &SessionSpec) -> Result<Box<dyn SessionRunner>> {
        if let Ok(mut specs) = self.specs.lock() {
            specs.push(spec.clone());
        }
        (self.create)(spec)
    }
}

/// A clock that only the runs of a [`TimedRunner`] move.
#[derive(Clone, Default)]
pub(crate) struct Micros(Arc<AtomicU64>);

impl Micros {
    pub(crate) fn clock(&self) -> crate::provider::pace::Clock {
        let micros = Arc::clone(&self.0);
        Arc::new(move || Duration::from_micros(micros.load(Ordering::SeqCst)))
    }
}

/// A session whose runs take the time of `tokens_per_ms` on [`Micros`].
pub(crate) struct TimedRunner {
    pub(crate) micros: Micros,
    pub(crate) tokens_per_ms: Arc<AtomicU64>,
    pub(crate) inner: FakeRunner,
}

impl SessionRunner for TimedRunner {
    fn run(&mut self, inputs: &[NamedTensor], outputs: &[TensorSpec]) -> Result<Vec<NamedTensor>> {
        let tokens = inputs
            .first()
            .map_or(0, |input| input.shape.iter().product::<usize>() as u64);
        let took = tokens * 1_000 / self.tokens_per_ms.load(Ordering::SeqCst);
        self.micros.0.fetch_add(took, Ordering::SeqCst);
        self.inner.run(inputs, outputs)
    }

    fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
        self.inner.reconfigure(limits)
    }
}

/// Event sink that records everything it receives.
#[derive(Clone, Default)]
pub(crate) struct CaptureSink {
    pub(crate) events: Arc<Mutex<Vec<InferEvent>>>,
}

impl CaptureSink {
    pub(crate) fn events(&self) -> Vec<InferEvent> {
        self.events
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }
}

impl InferEventSink for CaptureSink {
    fn emit(&self, event: InferEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event);
        }
    }
}
