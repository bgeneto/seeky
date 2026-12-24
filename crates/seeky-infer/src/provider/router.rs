//! The CPU fallback runner (SPEC-0012-R7, §5.6).
//!
//! A provider failure is a state change, not an exception: the failing call is
//! redone in full on CPU, all-or-nothing, and later calls go straight to CPU
//! until the next start. The runner is armed only after parity passes, so a
//! provider that cannot reproduce the reference output fails the parity gate
//! instead of being masked by the CPU rerun. An accelerator that a comparison
//! shows to be slower than the CPU is left in the same way (R67).

use super::pace::{Compared, MIN_BATCH_TOKENS, PaceWatch, batch_tokens};
use crate::Result;
use crate::session::{NamedTensor, SessionLimits, SessionRunner};
use seeky_core::{FallbackReason, TensorSpec};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

type FallbackFactory = Box<dyn Fn() -> Result<Box<dyn SessionRunner>> + Send + Sync>;
type FallbackHook = Box<dyn Fn(FallbackReason) + Send + Sync>;

/// Runs on the accelerator until it fails, then on CPU for the rest of the
/// process.
pub(crate) struct ResilientRunner {
    /// `None` once it failed: a dead session holds memory of its device.
    primary: Option<Box<dyn SessionRunner>>,
    fallback_factory: FallbackFactory,
    fallback: Option<Box<dyn SessionRunner>>,
    on_fallback: FallbackHook,
    armed: Arc<AtomicBool>,
    accelerator_allowed: bool,
    /// Compares the accelerator with the CPU; only for the indexing of text.
    pace: Option<PaceWatch>,
}

impl ResilientRunner {
    /// Wrap `primary`; `fallback_factory` creates the CPU runner on first use
    /// and `on_fallback` reports the state change once.
    pub(crate) fn new(
        primary: Box<dyn SessionRunner>,
        fallback_factory: FallbackFactory,
        on_fallback: FallbackHook,
        armed: Arc<AtomicBool>,
    ) -> Self {
        Self {
            primary: Some(primary),
            fallback_factory,
            fallback: None,
            on_fallback,
            armed,
            accelerator_allowed: true,
            pace: None,
        }
    }

    /// A runner for an accelerator that failed before: the CPU serves.
    pub(crate) fn on_cpu(
        fallback_factory: FallbackFactory,
        on_fallback: FallbackHook,
        armed: Arc<AtomicBool>,
    ) -> Self {
        Self {
            primary: None,
            fallback_factory,
            fallback: None,
            on_fallback,
            armed,
            accelerator_allowed: true,
            pace: None,
        }
    }
}

impl ResilientRunner {
    pub(crate) fn timed_by(mut self, pace: Option<PaceWatch>) -> Self {
        self.pace = pace;
        self
    }

    /// The outputs of a batch that ran on the CPU to compare it (SPEC-0012-R67);
    /// `None` when the accelerator has to run it.
    fn compare(
        &mut self,
        inputs: &[NamedTensor],
        outputs: &[TensorSpec],
    ) -> Option<Vec<NamedTensor>> {
        let pace = self.pace.as_mut().filter(|pace| pace.comparing())?;
        match pace.compare(&self.fallback_factory, inputs, outputs) {
            Compared::Outputs(rows) => Some(rows),
            Compared::CpuTakesOver(rows, cpu) => {
                (self.on_fallback)(FallbackReason::SlowerThanCpu);
                self.leave_accelerator();
                self.fallback = Some(cpu);
                Some(rows)
            }
            Compared::Failed => None,
        }
    }

    fn leave_accelerator(&mut self) {
        self.primary = None;
        self.pace = None;
    }
}

impl SessionRunner for ResilientRunner {
    fn run(&mut self, inputs: &[NamedTensor], outputs: &[TensorSpec]) -> Result<Vec<NamedTensor>> {
        let on_accelerator = self.accelerator_allowed && self.primary.is_some();
        let timed_tokens =
            (on_accelerator && self.pace.is_some() && self.armed.load(Ordering::SeqCst))
                .then(|| batch_tokens(inputs))
                .flatten()
                .filter(|tokens| *tokens >= MIN_BATCH_TOKENS);
        if timed_tokens.is_some()
            && let Some(rows) = self.compare(inputs, outputs)
        {
            return Ok(rows);
        }
        if on_accelerator && let Some(primary) = self.primary.as_mut() {
            let started = self.pace.as_ref().map(PaceWatch::now);
            // Borrowed inputs: an accelerator call copies no tensor to reach
            // the session, and the rare CPU fallback re-reads the same buffers
            // (S4.2). Load-time failures must reach the caller so parity and
            // fallback can classify them (R6, §5.9).
            let result = primary.run(inputs, outputs);
            if result.is_ok()
                && let (Some(pace), Some(tokens), Some(started)) =
                    (self.pace.as_mut(), timed_tokens, started)
            {
                pace.ran(tokens, started);
            }
            if result.is_ok() || !self.armed.load(Ordering::SeqCst) {
                return result;
            }
            // Emit before the retry so the event is reported even if the CPU
            // runner also fails; the registry dedupes per tuple.
            (self.on_fallback)(FallbackReason::RuntimeFailed);
            self.leave_accelerator();
        }
        let mut fallback = match self.fallback.take() {
            Some(fallback) => fallback,
            None => (self.fallback_factory)()?,
        };
        let result = fallback.run(inputs, outputs);
        self.fallback = Some(fallback);
        result
    }

    fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
        if let Some(primary) = self.primary.as_mut() {
            primary.reconfigure(limits)?;
        }
        if let Some(fallback) = self.fallback.as_mut() {
            fallback.reconfigure(limits)?;
        }
        Ok(())
    }

    fn set_accelerator_allowed(&mut self, allowed: bool) {
        self.accelerator_allowed = allowed;
        if allowed && self.primary.is_some() {
            self.fallback = None;
        }
        if !allowed && let Some(pace) = self.pace.as_mut() {
            pace.abandon();
        }
    }

    fn serving_cpu_fallback(&self) -> bool {
        self.primary.is_none() || !self.accelerator_allowed
    }

    fn set_shrink_arena(&mut self, shrink: bool) {
        if let Some(primary) = self.primary.as_mut() {
            primary.set_shrink_arena(shrink);
        }
        if let Some(fallback) = self.fallback.as_mut() {
            fallback.set_shrink_arena(shrink);
        }
        if let Some(pace) = self.pace.as_mut() {
            pace.set_shrink_arena(shrink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeRunner;
    use crate::session::TensorValues;
    use seeky_core::{ProviderKind, TensorDtype, TensorRole, Workload};
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    fn outputs() -> Vec<TensorSpec> {
        vec![TensorSpec {
            name: "sentence_embedding".to_string(),
            dtype: TensorDtype::F32,
            role: TensorRole::Embeddings,
        }]
    }

    fn inputs() -> Vec<NamedTensor> {
        vec![NamedTensor {
            name: "input_ids".to_string(),
            dtype: TensorDtype::I64,
            shape: vec![1, 2],
            values: TensorValues::I64(vec![3, 4]),
        }]
    }

    /// Fails the first `failures` calls, then serves embeddings.
    struct FlakyRunner {
        remaining: usize,
    }

    impl SessionRunner for FlakyRunner {
        fn run(
            &mut self,
            _inputs: &[NamedTensor],
            _outputs: &[TensorSpec],
        ) -> Result<Vec<NamedTensor>> {
            if self.remaining > 0 {
                self.remaining -= 1;
                return Err(seeky_core::InferError::Runtime {
                    provider: ProviderKind::OpenVino,
                    code: 1,
                });
            }
            Ok(vec![NamedTensor {
                name: "sentence_embedding".to_string(),
                dtype: TensorDtype::F32,
                shape: vec![1, 2],
                values: TensorValues::F32(vec![1.0, 0.0]),
            }])
        }

        fn reconfigure(&mut self, _limits: SessionLimits) -> Result<()> {
            Ok(())
        }
    }

    // SPEC-0012-R7
    #[test]
    fn runtime_failure_is_redone_on_cpu_all_or_nothing() {
        let armed = Arc::new(AtomicBool::new(true));
        let fallbacks = Arc::new(AtomicUsize::new(0));
        let hook = Arc::clone(&fallbacks);
        let cpu_calls = Arc::new(AtomicUsize::new(0));
        let created = Arc::clone(&cpu_calls);
        let mut runner = ResilientRunner::new(
            Box::new(FlakyRunner { remaining: 1 }),
            Box::new(move || {
                created.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Query,
                    2,
                )))
            }),
            Box::new(move |_| {
                hook.fetch_add(1, Ordering::SeqCst);
            }),
            armed,
        );
        // The failing call still returns a complete result, from CPU.
        let inputs = inputs();
        let rows = runner.run(&inputs, &outputs()).expect("served on CPU");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].shape, vec![1, 2]);
        assert_eq!(fallbacks.load(Ordering::SeqCst), 1);
        assert_eq!(cpu_calls.load(Ordering::SeqCst), 1);
        // Later calls go straight to CPU: no second fallback event.
        let _ = runner.run(&inputs, &outputs()).expect("cpu");
        assert_eq!(fallbacks.load(Ordering::SeqCst), 1);
        assert_eq!(cpu_calls.load(Ordering::SeqCst), 1);
    }

    // SPEC-0012-R7
    #[test]
    fn unarmed_runner_never_masks_a_load_failure() {
        let armed = Arc::new(AtomicBool::new(false));
        let fallbacks = Arc::new(AtomicUsize::new(0));
        let hook = Arc::clone(&fallbacks);
        let mut runner = ResilientRunner::new(
            Box::new(FlakyRunner { remaining: 1 }),
            Box::new(|| {
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Query,
                    2,
                )))
            }),
            Box::new(move |_| {
                hook.fetch_add(1, Ordering::SeqCst);
            }),
            armed,
        );
        let inputs = inputs();
        assert!(runner.run(&inputs, &outputs()).is_err());
        assert_eq!(fallbacks.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn reallowing_accelerator_drops_transient_cpu_fallback_session() {
        let armed = Arc::new(AtomicBool::new(true));
        let created = Arc::new(AtomicUsize::new(0));
        let created_clone = Arc::clone(&created);
        let mut runner = ResilientRunner::new(
            Box::new(FakeRunner::embedding(
                ProviderKind::WebGpu,
                Workload::Indexing,
                2,
            )),
            Box::new(move || {
                created_clone.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Indexing,
                    2,
                )))
            }),
            Box::new(|_| {}),
            armed,
        );
        runner.set_accelerator_allowed(false);
        assert!(runner.serving_cpu_fallback());
        let inputs = inputs();
        let _ = runner.run(&inputs, &outputs()).expect("cpu fallback");
        assert_eq!(created.load(Ordering::SeqCst), 1);
        assert!(runner.fallback.is_some());

        // Returning to AC drops the transient CPU fallback session.
        runner.set_accelerator_allowed(true);
        assert!(!runner.serving_cpu_fallback());
        assert!(runner.fallback.is_none());
        let _ = runner.run(&inputs, &outputs()).expect("webgpu resumed");
        assert_eq!(created.load(Ordering::SeqCst), 1);
    }
    /// Records the address of the payload the primary session was handed.
    struct PointerRunner {
        seen: Arc<Mutex<Vec<usize>>>,
    }

    impl SessionRunner for PointerRunner {
        fn run(
            &mut self,
            inputs: &[NamedTensor],
            outputs: &[TensorSpec],
        ) -> Result<Vec<NamedTensor>> {
            let address = inputs
                .first()
                .and_then(|input| match &input.values {
                    TensorValues::I64(values) => Some(values.as_ptr() as usize),
                    _ => None,
                })
                .unwrap_or(0);
            if let Ok(mut seen) = self.seen.lock() {
                seen.push(address);
            }
            Ok(vec![NamedTensor {
                name: outputs[0].name.clone(),
                dtype: TensorDtype::F32,
                shape: vec![1, 2],
                values: TensorValues::F32(vec![1.0, 0.0]),
            }])
        }

        fn reconfigure(&mut self, _limits: SessionLimits) -> Result<()> {
            Ok(())
        }
    }

    // SPEC-0012-R7, plan S4.2: the accelerator path hands the caller's own
    // buffers to the primary session. A clone would surface as a different
    // payload address, so the recorded address proves the happy path copies
    // nothing — the OCR det page alone is ~33.5 MB per call.
    #[test]
    fn resilient_runner_avoids_input_clone_on_primary_success() {
        let armed = Arc::new(AtomicBool::new(true));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let fallbacks = Arc::new(AtomicUsize::new(0));
        let hook = Arc::clone(&fallbacks);
        let mut runner = ResilientRunner::new(
            Box::new(PointerRunner {
                seen: Arc::clone(&seen),
            }),
            Box::new(|| {
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    Workload::Query,
                    2,
                )))
            }),
            Box::new(move |_| {
                hook.fetch_add(1, Ordering::SeqCst);
            }),
            armed,
        );
        let inputs = inputs();
        let address = match &inputs[0].values {
            TensorValues::I64(values) => values.as_ptr() as usize,
            _ => 0,
        };
        let rows = runner.run(&inputs, &outputs()).expect("primary served");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            seen.lock().map(|seen| seen.clone()).unwrap_or_default(),
            vec![address],
            "the primary session reads the caller's payload, not a copy"
        );
        assert_eq!(
            fallbacks.load(Ordering::SeqCst),
            0,
            "no fallback for a healthy accelerator"
        );
    }
}
