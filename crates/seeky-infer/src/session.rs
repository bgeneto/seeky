//! Session abstraction: named tensors, the `SessionRunner` trait, and the
//! explicit-path ONNX Runtime implementation (SPEC-0005 §4.3, R6, R18).
//!
//! `SessionRunner` is crate-private so every hardware-free test can substitute
//! a deterministic fake and `ort` never appears in a public signature.

use crate::Result;
use half::f16;
use ort::session::{Session, builder::GraphOptimizationLevel};
use ort::value::Tensor;
use seeky_core::{
    InferError, Precision, ProviderKind, ProviderPolicy, ShapeMode, TensorDtype, TensorSpec,
    Workload,
};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Thread and batching limits of one session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SessionLimits {
    pub intra_op_threads: usize,
    pub inter_op_threads: usize,
}

/// Tensor payload of one named input or output.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TensorValues {
    I64(Vec<i64>),
    F32(Vec<f32>),
    /// Logical `f32` values; the real runner converts on the boundary.
    F16(Vec<f32>),
}

impl TensorValues {}

/// One named tensor with its declared dtype and shape.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NamedTensor {
    pub name: String,
    pub dtype: TensorDtype,
    pub shape: Vec<usize>,
    pub values: TensorValues,
}

impl NamedTensor {
    pub(crate) fn i64(name: &str, shape: Vec<usize>, values: Vec<i64>) -> Self {
        Self {
            name: name.to_string(),
            dtype: TensorDtype::I64,
            shape,
            values: TensorValues::I64(values),
        }
    }

    pub(crate) fn f32(name: &str, shape: Vec<usize>, values: Vec<f32>) -> Self {
        Self {
            name: name.to_string(),
            dtype: TensorDtype::F32,
            shape,
            values: TensorValues::F32(values),
        }
    }

    pub(crate) fn f32_values(&self) -> Result<&[f32]> {
        match &self.values {
            TensorValues::F32(values) | TensorValues::F16(values) => Ok(values),
            _ => Err(InferError::ShapeMismatch {
                expected: "f32".to_string(),
                got: format!("{:?}", self.dtype),
            }),
        }
    }
}

/// Everything needed to create one session.
///
/// `workload`, `precision`, `shape_mode`, `model_id`, and `variant_id` are part
/// of the factory contract: the CPU adapter reads the paths and limits, tests
/// read the rest, and Phase 5 EP registration consumes the hints.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) struct SessionSpec {
    pub provider: ProviderKind,
    pub workload: Workload,
    pub precision: Precision,
    pub file: PathBuf,
    pub intra_op_threads: usize,
    pub inter_op_threads: usize,
    pub graph_optimization: Option<String>,
    pub cache_path: Option<PathBuf>,
    pub shape_mode: ShapeMode,
    pub model_id: String,
    pub variant_id: String,
}

/// A runnable session. `ort` requires `&mut self`, so every pool holds a lock.
pub(crate) trait SessionRunner: Send {
    fn run(&mut self, inputs: Vec<NamedTensor>, outputs: &[TensorSpec])
    -> Result<Vec<NamedTensor>>;

    fn reconfigure(&mut self, limits: SessionLimits) -> Result<()>;
}

/// ONNX Runtime session builder, kept crate-private so no ORT type crosses the
/// crate boundary (SPEC-0005-R8, SPEC-0012-R1). EP loaders register here.
pub(crate) type SessionBuilder = ort::session::builder::SessionBuilder;

/// Creates sessions. Production uses [`OrtFactory`]; tests use fake runners.
pub(crate) trait SessionFactory: Send + Sync {
    fn create(&self, spec: &SessionSpec) -> Result<Box<dyn SessionRunner>>;
}

/// Production factory backed by the real ONNX Runtime.
pub(crate) struct OrtFactory;

impl SessionFactory for OrtFactory {
    fn create(&self, spec: &SessionSpec) -> Result<Box<dyn SessionRunner>> {
        Ok(Box::new(OrtSessionRunner::create(spec)?))
    }
}

/// Process-wide ORT initialization, by explicit absolute path (R6).
static ORT_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Initialize ONNX Runtime from an explicit path; idempotent for the same path.
pub(crate) fn init_runtime(path: &Path) -> Result<()> {
    if !path.is_file() {
        return Err(InferError::MissingAsset {
            kind: seeky_core::AssetKind::Runtime,
        });
    }
    let canonical = path
        .canonicalize()
        .map_err(|error| InferError::Io(error.kind()))?;
    if let Some(existing) = ORT_PATH.get() {
        return if existing == &canonical {
            Ok(())
        } else {
            Err(InferError::Io(std::io::ErrorKind::AlreadyExists))
        };
    }
    ort::init_from(canonical.to_string_lossy().to_string())
        .commit()
        .map_err(|_| runtime_error(-1))?;
    let _ = ORT_PATH.set(canonical);
    Ok(())
}

/// Real ONNX Runtime session.
pub(crate) struct OrtSessionRunner {
    session: Session,
    limits: SessionLimits,
}

impl OrtSessionRunner {
    pub(crate) fn create(spec: &SessionSpec) -> Result<Self> {
        if !spec.file.is_file() {
            return Err(InferError::MissingAsset {
                kind: seeky_core::AssetKind::ModelWeights,
            });
        }
        if spec.provider != ProviderKind::Cpu {
            // WP-2.1 ships the CPU EP only; Phase 5 registers accelerator EPs
            // by explicit path (ADR-0025, SPEC-0012). Fail closed so the
            // caller can fall back to CPU with an event.
            return Err(InferError::ProviderUnavailable {
                provider: spec.provider,
            });
        }
        if ORT_PATH.get().is_none() {
            return Err(InferError::MissingAsset {
                kind: seeky_core::AssetKind::Runtime,
            });
        }
        let mut builder = Session::builder().map_err(|_| runtime_error(-1))?;
        builder = builder
            .with_intra_threads(spec.intra_op_threads.max(1))
            .map_err(|_| runtime_error(-1))?;
        builder = builder
            .with_inter_threads(spec.inter_op_threads)
            .map_err(|_| runtime_error(-1))?;
        if let Some(level) = optimization_level(spec.graph_optimization.as_deref()) {
            builder = builder
                .with_optimization_level(level)
                .map_err(|_| runtime_error(-1))?;
        }
        if let Some(cache_path) = &spec.cache_path {
            if let Some(parent) = cache_path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| InferError::Io(error.kind()))?;
            }
            builder = builder
                .with_optimized_model_path(cache_path)
                .map_err(|_| runtime_error(-1))?;
        }
        let session = builder
            .commit_from_file(&spec.file)
            .map_err(|_| runtime_error(-1))?;
        Ok(Self {
            session,
            limits: SessionLimits {
                intra_op_threads: spec.intra_op_threads,
                inter_op_threads: spec.inter_op_threads,
            },
        })
    }
}

fn runtime_error(code: i32) -> InferError {
    InferError::Runtime {
        provider: ProviderKind::Cpu,
        code,
    }
}

fn optimization_level(value: Option<&str>) -> Option<GraphOptimizationLevel> {
    match value.unwrap_or("all") {
        "disable" => Some(GraphOptimizationLevel::Level1),
        "basic" => Some(GraphOptimizationLevel::Level1),
        "extended" => Some(GraphOptimizationLevel::Level2),
        "all" => Some(GraphOptimizationLevel::Level3),
        _ => None,
    }
}

impl SessionRunner for OrtSessionRunner {
    fn run(
        &mut self,
        inputs: Vec<NamedTensor>,
        outputs: &[TensorSpec],
    ) -> Result<Vec<NamedTensor>> {
        let mut feeds: Vec<(String, ort::session::SessionInputValue<'_>)> =
            Vec::with_capacity(inputs.len());
        for input in inputs {
            let value = match &input.values {
                TensorValues::I64(values) => {
                    Tensor::from_array((input.shape.clone(), values.clone()))
                        .map_err(|_| runtime_error(-1))?
                        .into_dyn()
                }
                TensorValues::F32(values) => {
                    Tensor::from_array((input.shape.clone(), values.clone()))
                        .map_err(|_| runtime_error(-1))?
                        .into_dyn()
                }
                TensorValues::F16(values) => {
                    let values: Vec<f16> = values.iter().copied().map(f16::from_f32).collect();
                    Tensor::from_array((input.shape.clone(), values))
                        .map_err(|_| runtime_error(-1))?
                        .into_dyn()
                }
            };
            feeds.push((input.name, value.into()));
        }
        let available = self.session.run(feeds).map_err(|_| runtime_error(-1))?;
        let mut result = Vec::with_capacity(outputs.len());
        for output in outputs {
            let value = available
                .get(&output.name)
                .ok_or_else(|| InferError::ShapeMismatch {
                    expected: output.name.clone(),
                    got: "missing output".to_string(),
                })?;
            result.push(extract_tensor(&output.name, output.dtype, value)?);
        }
        Ok(result)
    }

    fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
        if limits == self.limits {
            return Ok(());
        }
        // ORT session thread counts are fixed at creation; the caller rebuilds
        // the indexing session lazily instead (SPEC-0005 §5.4). Only the
        // bookkeeping changes here so a no-op reconfigure is not an error.
        self.limits = limits;
        Ok(())
    }
}

fn extract_tensor(
    name: &str,
    dtype: TensorDtype,
    value: &ort::value::DynValue,
) -> Result<NamedTensor> {
    if dtype == TensorDtype::F16 {
        let (shape, data) =
            value
                .try_extract_tensor::<f16>()
                .map_err(|_| InferError::ShapeMismatch {
                    expected: name.to_string(),
                    got: "f16".to_string(),
                })?;
        let shape: Vec<usize> = shape.iter().map(|dim| (*dim).max(0) as usize).collect();
        let values = data.iter().map(|value| value.to_f32()).collect();
        return Ok(NamedTensor {
            name: name.to_string(),
            dtype: TensorDtype::F16,
            shape,
            values: TensorValues::F16(values),
        });
    }
    let (shape, data) =
        value
            .try_extract_tensor::<f32>()
            .map_err(|_| InferError::ShapeMismatch {
                expected: name.to_string(),
                got: "f32".to_string(),
            })?;
    let shape: Vec<usize> = shape.iter().map(|dim| (*dim).max(0) as usize).collect();
    Ok(NamedTensor {
        name: name.to_string(),
        dtype: TensorDtype::F32,
        shape,
        values: TensorValues::F32(data.to_vec()),
    })
}

/// Candidate provider order for a policy (SPEC-0005 §5.5 step 1).
///
/// The default build never names the frozen CUDA provider as a candidate under
/// any policy (SPEC-0012-R23): a policy that requests it yields the CPU
/// baseline, so the provider loop never registers, probes, or loads it. The PoC
/// candidate order exists only with the non-default `cuda-poc` developer
/// feature (R24).
#[must_use]
pub(crate) fn provider_candidates(policy: ProviderPolicy) -> Vec<ProviderKind> {
    match policy {
        ProviderPolicy::Auto | ProviderPolicy::Explicit(ProviderKind::Cpu) => {
            vec![ProviderKind::Cpu]
        }
        ProviderPolicy::Explicit(kind) => {
            if kind.frozen_refusal().is_some() {
                frozen_candidates()
            } else {
                vec![kind, ProviderKind::Cpu]
            }
        }
    }
}

/// Candidate order for a policy that names a frozen provider.
///
/// CPU only in every default and release build; the PoC order is restored only
/// by the debug-only `cuda-poc` feature (SPEC-0012-R24).
fn frozen_candidates() -> Vec<ProviderKind> {
    #[cfg(feature = "cuda-poc")]
    {
        crate::cuda_poc::candidates()
    }
    #[cfg(not(feature = "cuda-poc"))]
    {
        vec![ProviderKind::Cpu]
    }
}

/// Versioned, isolated ORT graph-optimization cache path (SPEC-0005-R18).
#[must_use]
pub(crate) fn ort_cache_path(
    cache_dir: &Path,
    model_sha256: &str,
    variant_id: &str,
    provider: ProviderKind,
) -> PathBuf {
    let model = if model_sha256.len() > 16 {
        &model_sha256[..16]
    } else {
        model_sha256
    };
    cache_dir
        .join("ort")
        .join(model)
        .join(sanitize_segment(variant_id))
        .join(provider.label())
        .join("optimized.onnx")
}

fn sanitize_segment(value: &str) -> String {
    value
        .chars()
        .map(|value| {
            if value.is_ascii_alphanumeric() || matches!(value, '.' | '_' | '-') {
                value
            } else {
                '_'
            }
        })
        .collect()
}

/// Smallest declared sequence bucket that fits `token_count`.
///
/// Returns `(bucket, truncated)`: `truncated` is true when `token_count`
/// exceeds the largest bucket and the input is cut at `max_tokens`.
#[must_use]
pub(crate) fn select_bucket(
    seq_lengths: &[u32],
    token_count: u32,
    max_tokens: u32,
) -> Option<(u32, bool)> {
    let mut buckets = seq_lengths.to_vec();
    buckets.sort_unstable();
    if buckets.is_empty() {
        return None;
    }
    let capped = token_count.min(max_tokens);
    let truncated = token_count > max_tokens || token_count > *buckets.last().unwrap_or(&0);
    let bucket = buckets
        .iter()
        .copied()
        .find(|bucket| *bucket >= capped)
        .unwrap_or(*buckets.last()?);
    Some((bucket, truncated))
}

/// Smallest declared batch bucket that fits `batch_size`.
#[must_use]
pub(crate) fn select_batch_bucket(batch_sizes: &[u32], batch_size: usize) -> Option<u32> {
    let mut buckets = batch_sizes.to_vec();
    buckets.sort_unstable();
    buckets
        .iter()
        .copied()
        .find(|bucket| *bucket as usize >= batch_size)
        .or_else(|| buckets.last().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0005-R16, SPEC-0012-R23
    #[test]
    fn auto_provider_resolves_to_cpu_in_v1() {
        assert_eq!(
            provider_candidates(ProviderPolicy::Auto),
            vec![ProviderKind::Cpu]
        );
        assert_eq!(
            provider_candidates(ProviderPolicy::Explicit(ProviderKind::Cpu)),
            vec![ProviderKind::Cpu]
        );
        assert_eq!(
            provider_candidates(ProviderPolicy::Explicit(ProviderKind::OpenVino)),
            vec![ProviderKind::OpenVino, ProviderKind::Cpu]
        );
        // CUDA is frozen: it is never a candidate in a default build.
        let cuda = provider_candidates(ProviderPolicy::Explicit(ProviderKind::Cuda));
        assert_eq!(cuda.last(), Some(&ProviderKind::Cpu));
        #[cfg(not(feature = "cuda-poc"))]
        assert_eq!(
            cuda,
            vec![ProviderKind::Cpu],
            "the default build never registers or probes CUDA"
        );
        #[cfg(feature = "cuda-poc")]
        assert_eq!(cuda, vec![ProviderKind::Cuda, ProviderKind::Cpu]);
    }

    // SPEC-0005-R18
    #[test]
    fn static_bucket_picks_smallest_fitting_length() {
        let buckets = [512, 64, 128, 256];
        assert_eq!(select_bucket(&buckets, 1, 512), Some((64, false)));
        assert_eq!(select_bucket(&buckets, 64, 512), Some((64, false)));
        assert_eq!(select_bucket(&buckets, 65, 512), Some((128, false)));
        assert_eq!(select_bucket(&buckets, 300, 512), Some((512, false)));
        assert_eq!(select_bucket(&[], 1, 512), None);
        assert_eq!(select_batch_bucket(&[8, 1], 1), Some(1));
        assert_eq!(select_batch_bucket(&[1, 8], 5), Some(8));
        assert_eq!(select_batch_bucket(&[1, 8], 9), Some(8));
    }

    // SPEC-0005-R18
    #[test]
    fn static_bucket_reports_truncation_at_max_tokens() {
        let (bucket, truncated) = select_bucket(&[64, 128, 256], 300, 512).expect("bucket");
        assert_eq!(bucket, 256);
        assert!(truncated, "input longer than the largest bucket truncates");
        let (_, truncated) = select_bucket(&[64, 128, 256], 300, 200).expect("bucket");
        assert!(truncated, "max_tokens caps the input");
        let (_, truncated) = select_bucket(&[512], 100, 512).expect("bucket");
        assert!(!truncated);
    }

    // SPEC-0005-R18
    #[test]
    fn ort_cache_path_is_versioned_and_isolated() {
        let sha = "a".repeat(64);
        let path = ort_cache_path(Path::new("cache"), &sha, "fp32-cpu", ProviderKind::Cpu);
        assert_eq!(
            path,
            Path::new("cache")
                .join("ort")
                .join("a".repeat(16))
                .join("fp32-cpu")
                .join("cpu")
                .join("optimized.onnx")
        );
        let other = ort_cache_path(
            Path::new("cache"),
            &sha,
            "int8-dynamic-cpu",
            ProviderKind::Cpu,
        );
        assert_ne!(path, other);
        let npu = ort_cache_path(Path::new("cache"), &sha, "fp32-cpu", ProviderKind::OpenVino);
        assert_ne!(path, npu);
        assert!(path.to_string_lossy().contains("ort"));
        assert!(
            !path
                .to_string_lossy()
                .contains('/'.to_string().repeat(3).as_str())
        );
    }

    // SPEC-0005-R6
    #[test]
    fn explicit_ort_path_missing_returns_typed_error() {
        let missing = std::env::temp_dir().join("seeky-missing-ort-library-xyz.dll");
        let _ = std::fs::remove_file(&missing);
        assert!(matches!(
            init_runtime(&missing),
            Err(InferError::MissingAsset {
                kind: seeky_core::AssetKind::Runtime
            })
        ));
        assert!(matches!(
            OrtSessionRunner::create(&SessionSpec {
                provider: ProviderKind::Cpu,
                workload: Workload::Query,
                precision: Precision::Fp32,
                file: missing.clone(),
                intra_op_threads: 1,
                inter_op_threads: 1,
                graph_optimization: None,
                cache_path: None,
                shape_mode: ShapeMode::Dynamic,
                model_id: "m".into(),
                variant_id: "v".into(),
            }),
            Err(InferError::MissingAsset { .. })
        ));
    }

    // SPEC-0005-R6, SPEC-0005 §6.3
    #[test]
    fn inference_sources_have_no_unsafe_env_or_gety_discovery() {
        let source_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut checked = 0;
        for entry in std::fs::read_dir(&source_dir).expect("read src") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|value| value.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read source");
            let banned = [
                concat!("unsafe", " {"),
                concat!("set", "_var"),
                concat!("remove", "_var"),
                concat!("ai", ".gety"),
                concat!("gety", "_data_dir"),
            ];
            for banned in banned {
                assert!(
                    !text.contains(banned),
                    "{} must not contain {banned}",
                    path.display()
                );
            }
            checked += 1;
        }
        assert!(checked >= 1);
    }
}
