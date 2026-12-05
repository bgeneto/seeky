//! The CPU fallback runner (SPEC-0012-R7, §5.6).
//!
//! A provider failure is a state change, not an exception: the failing call is
//! redone in full on CPU, all-or-nothing, and later calls go straight to CPU
//! until the next start. The runner is armed only after parity passes, so a
//! provider that cannot reproduce the reference output fails the parity gate
//! instead of being masked by the CPU rerun.

use crate::Result;
use crate::session::{NamedTensor, SessionLimits, SessionRunner};
use seeky_core::TensorSpec;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

type FallbackFactory = Box<dyn Fn() -> Result<Box<dyn SessionRunner>> + Send + Sync>;
type FallbackHook = Box<dyn Fn() + Send + Sync>;

/// Runs on the accelerator until it fails, then on CPU for the rest of the
/// process.
pub(crate) struct ResilientRunner {
    primary: Box<dyn SessionRunner>,
    fallback_factory: FallbackFactory,
    fallback: Option<Box<dyn SessionRunner>>,
    on_fallback: FallbackHook,
    armed: Arc<AtomicBool>,
    accelerator_allowed: bool,
    failed: bool,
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
            primary,
            fallback_factory,
            fallback: None,
            on_fallback,
            armed,
            accelerator_allowed: true,
            failed: false,
        }
    }
}

impl SessionRunner for ResilientRunner {
    fn run(
        &mut self,
        inputs: Vec<NamedTensor>,
        outputs: &[TensorSpec],
    ) -> Result<Vec<NamedTensor>> {
        if self.serving_cpu_fallback() {
            if self.fallback.is_none() {
                self.fallback = Some((self.fallback_factory)()?);
            }
            if let Some(fallback) = self.fallback.as_mut() {
                return fallback.run(inputs, outputs);
            }
        }
        if !self.armed.load(Ordering::SeqCst) {
            // Load-time failures must reach the caller so parity/fallback can
            // classify them (R6, §5.9).
            return self.primary.run(inputs, outputs);
        }
        match self.primary.run(inputs.clone(), outputs) {
            Ok(rows) => Ok(rows),
            Err(_accelerator_failure) => {
                // Emit before the retry so the event is reported even if the
                // CPU runner also fails; the registry dedupes per tuple.
                (self.on_fallback)();
                self.failed = true;
                self.run(inputs, outputs)
            }
        }
    }

    fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
        self.primary.reconfigure(limits)?;
        if let Some(fallback) = self.fallback.as_mut() {
            fallback.reconfigure(limits)?;
        }
        Ok(())
    }

    fn set_accelerator_allowed(&mut self, allowed: bool) {
        self.accelerator_allowed = allowed;
        if allowed && !self.failed {
            self.fallback = None;
        }
    }

    fn serving_cpu_fallback(&self) -> bool {
        self.failed || !self.accelerator_allowed
    }

    fn set_shrink_arena(&mut self, shrink: bool) {
        self.primary.set_shrink_arena(shrink);
        if let Some(fallback) = self.fallback.as_mut() {
            fallback.set_shrink_arena(shrink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeRunner;
    use crate::session::TensorValues;
    use seeky_core::{ProviderKind, TensorDtype, TensorRole, Workload};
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
            _inputs: Vec<NamedTensor>,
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
            Box::new(move || {
                hook.fetch_add(1, Ordering::SeqCst);
            }),
            armed,
        );
        // The failing call still returns a complete result, from CPU.
        let rows = runner.run(inputs(), &outputs()).expect("served on CPU");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].shape, vec![1, 2]);
        assert_eq!(fallbacks.load(Ordering::SeqCst), 1);
        assert_eq!(cpu_calls.load(Ordering::SeqCst), 1);
        // Later calls go straight to CPU: no second fallback event.
        let _ = runner.run(inputs(), &outputs()).expect("cpu");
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
            Box::new(move || {
                hook.fetch_add(1, Ordering::SeqCst);
            }),
            armed,
        );
        assert!(runner.run(inputs(), &outputs()).is_err());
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
            Box::new(|| {}),
            armed,
        );
        runner.set_accelerator_allowed(false);
        assert!(runner.serving_cpu_fallback());
        let _ = runner.run(inputs(), &outputs()).expect("cpu fallback");
        assert_eq!(created.load(Ordering::SeqCst), 1);
        assert!(runner.fallback.is_some());

        // Returning to AC drops the transient CPU fallback session.
        runner.set_accelerator_allowed(true);
        assert!(!runner.serving_cpu_fallback());
        assert!(runner.fallback.is_none());
        let _ = runner.run(inputs(), &outputs()).expect("webgpu resumed");
        assert_eq!(created.load(Ordering::SeqCst), 1);
    }
}
