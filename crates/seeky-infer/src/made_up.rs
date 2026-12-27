//! Sessions that a test of another crate makes up. The feature `made-up-sessions` turns this on,
//! and only tests ask for it.
//!
//! The model folder, the tokenizer, the comparison with the CPU, the choice of the provider, and
//! the fallback are the real ones. Only what a session computes is made up.

use crate::Result;
use crate::provider::HardwareProbe;
use crate::runtime::ModelRegistry;
use crate::session::{
    NamedTensor, SessionFactory, SessionLimits, SessionRunner, SessionSpec, TensorValues,
};
use crate::tokens::RealTokenizerFactory;
use seeky_core::{
    CpuInfo, GpuInfo, GpuVendor, InferError, InferEventSink, NpuInfo, PowerState, ProviderKind,
    TensorDtype, TensorSpec, Workload,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What a session computes: one vector for the tokens of each text.
pub type MadeUpSession = Box<dyn FnMut(&[Vec<i64>]) -> Result<Vec<Vec<f32>>> + Send>;

/// Makes the session of a provider, or fails like a provider that does not load.
pub type MakeSession = dyn Fn(ProviderKind, Workload) -> Result<MadeUpSession> + Send + Sync;

impl ModelRegistry {
    /// A registry with made-up sessions. It needs no ONNX Runtime and finds no hardware.
    #[must_use]
    pub fn with_made_up_sessions(
        cache_dir: PathBuf,
        events: Arc<dyn InferEventSink>,
        make: Arc<MakeSession>,
    ) -> Self {
        let mut registry = Self::with_factory(
            cache_dir,
            events,
            Arc::new(Factory(make)),
            Arc::new(RealTokenizerFactory),
        );
        registry.set_probe(Arc::new(MadeUpHardware(Vec::new())));
        registry
    }

    /// Give a registry with made-up sessions a dedicated graphics card that WebGPU can use.
    /// `plugin` stands for the installed WebGPU plugin and only has to be a file.
    #[must_use]
    pub fn with_made_up_card(mut self, plugin: &Path) -> Self {
        let card = GpuInfo {
            vendor: GpuVendor::Nvidia,
            is_discrete: true,
            device_index: 0,
            device_name: None,
            driver_version: None,
        };
        self.set_probe(Arc::new(MadeUpHardware(vec![card])));
        self.attach_webgpu_library(plugin);
        self
    }
}

struct Factory(Arc<MakeSession>);

impl SessionFactory for Factory {
    fn create(&self, spec: &SessionSpec) -> Result<Box<dyn SessionRunner>> {
        Ok(Box::new(Runner((self.0)(spec.provider, spec.workload)?)))
    }
}

struct Runner(MadeUpSession);

impl SessionRunner for Runner {
    fn run(&mut self, inputs: &[NamedTensor], outputs: &[TensorSpec]) -> Result<Vec<NamedTensor>> {
        let (Some(output), Some(tokens)) = (outputs.first(), tokens(inputs)) else {
            return Err(InferError::ShapeMismatch {
                expected: "input_ids, attention_mask, and one output".into(),
                got: format!("{} inputs, {} outputs", inputs.len(), outputs.len()),
            });
        };
        let vectors = (self.0)(&tokens)?;
        Ok(vec![NamedTensor {
            name: output.name.clone(),
            dtype: TensorDtype::F32,
            shape: vec![vectors.len(), vectors.first().map_or(0, Vec::len)],
            values: TensorValues::F32(vectors.concat()),
        }])
    }

    fn reconfigure(&mut self, _limits: SessionLimits) -> Result<()> {
        Ok(())
    }
}

/// The tokens of each row, without the padding.
fn tokens(inputs: &[NamedTensor]) -> Option<Vec<Vec<i64>>> {
    let values = |name: &str| {
        inputs.iter().find_map(|input| match &input.values {
            TensorValues::I64(values) if input.name == name => Some((values, input.shape.get(1)?)),
            _ => None,
        })
    };
    let (ids, width) = values("input_ids")?;
    let (mask, _) = values("attention_mask")?;
    let row = |(ids, mask): (&[i64], &[i64])| {
        let pairs = ids.iter().zip(mask);
        pairs
            .filter(|(_, mask)| **mask != 0)
            .map(|(id, _)| *id)
            .collect()
    };
    let width = (*width).max(1);
    Some(ids.chunks(width).zip(mask.chunks(width)).map(row).collect())
}

/// A computer on mains power with these graphics cards and no other device.
struct MadeUpHardware(Vec<GpuInfo>);

impl HardwareProbe for MadeUpHardware {
    fn cpu(&self) -> Option<CpuInfo> {
        None
    }

    fn npus(&self) -> Option<Vec<NpuInfo>> {
        Some(Vec::new())
    }

    fn gpus(&self) -> Option<Vec<GpuInfo>> {
        Some(self.0.clone())
    }

    fn power(&self) -> Option<PowerState> {
        Some(PowerState::Ac)
    }
}
