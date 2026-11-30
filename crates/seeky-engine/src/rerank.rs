//! Engine-owned reranker construction and instance cache (WP-4.8, ADR-0027).
//!
//! The cross-encoder is a progressive refinement: the refined ordering is
//! already final when reranking starts, so every absence and failure here is a
//! typed no-op that keeps the previous ordering and lets the pass report
//! `Skipped { reason: NoModel }` (SPEC-0010-R48).
//!
//! Construction is **off by default**. The delivered build names no pack
//! directory ([`RerankPackConfig::none`]), so [`RerankerCache::ensure`] never
//! touches the disk, the provider registry, or an inference session. A build
//! that names a pack loads it once through [`RerankPackLoader`], keeps the
//! instance, and reuses it for the life of the engine: the engine only drops it
//! on [`RerankerCache::invalidate`] (a catalog or variant change).
//!
//! No lock is held across construction: [`RerankerCache::ensure`] takes
//! `&mut self`, so the engine runs it on a load/activation path and the search
//! path only clones an `Arc` out of the finished cache (SPEC-0010-R45).

use seeky_core::{CrossEncoderReranker, InferError, SessionConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where the provisioned reranker pack comes from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RerankPackConfig {
    /// Directory holding the pack's `model.json` and artifacts. `None` is the
    /// delivered default: no reranker, every pass reports `NoModel`.
    pub dir: Option<PathBuf>,
}

impl RerankPackConfig {
    /// The delivered default: no pack, no construction.
    #[must_use]
    pub const fn none() -> Self {
        Self { dir: None }
    }

    /// A configuration that names one pack directory.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: Some(dir.into()),
        }
    }
}

/// Why no cross-encoder is active. Every value is a no-op, never an error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RerankAbsence {
    /// The ranking configuration disabled reranking.
    Disabled,
    /// No pack directory is configured (the delivered default).
    NoPack,
    /// The configured directory holds no `model.json`.
    NoManifest,
    /// The pack's manifest declares no cross-encoder (a stale path to an
    /// embedder, for example).
    NotAReranker,
}

/// Why a present pack cannot serve. Typed and copyable so one reason can be
/// reported without retaining (or re-deriving) the inference error, and so a
/// broken pack is not re-loaded on every pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RerankFailure {
    /// The manifest is malformed or violates the v1 schema.
    Manifest,
    /// The ADR-0022 licence gate rejected the pack.
    License,
    /// A declared artifact is missing.
    MissingAsset,
    /// A declared artifact failed its digest check.
    Checksum,
    /// Parity-on-load rejected the pack on the CPU provider.
    Parity,
    /// No variant matches the selected provider.
    Unsupported,
    /// The runtime or tokenizer failed while loading.
    Runtime,
}

impl RerankFailure {
    /// Project an inference failure onto the reasons the engine reports.
    #[must_use]
    pub fn from_infer(error: &InferError) -> Self {
        match error {
            InferError::ManifestInvalid { .. } | InferError::InvalidAssetPath => Self::Manifest,
            InferError::LicenseRejected { .. } => Self::License,
            InferError::MissingAsset { .. } | InferError::ComponentNotFound { .. } => {
                Self::MissingAsset
            }
            InferError::ChecksumMismatch { .. } => Self::Checksum,
            InferError::ParityFailed { .. } => Self::Parity,
            InferError::NoCompatibleVariant { .. } | InferError::ProviderUnavailable { .. } => {
                Self::Unsupported
            }
            _ => Self::Runtime,
        }
    }
}

/// The outcome of one construction attempt.
#[derive(Clone)]
pub enum RerankStatus {
    /// Nothing to load: a typed no-op (the pass keeps its refined ordering).
    Absent {
        /// Which absence applies.
        reason: RerankAbsence,
    },
    /// A configured pack that cannot serve. The pass fails open (R48).
    Unavailable {
        /// Which failure applies.
        reason: RerankFailure,
    },
    /// A loaded, parity-verified cross-encoder.
    Ready {
        /// The engine-owned instance handed to every pass.
        instance: Arc<dyn CrossEncoderReranker>,
    },
}

impl RerankStatus {
    /// The loaded instance, if any.
    #[must_use]
    pub fn instance(&self) -> Option<Arc<dyn CrossEncoderReranker>> {
        match self {
            Self::Ready { instance } => Some(Arc::clone(instance)),
            Self::Absent { .. } | Self::Unavailable { .. } => None,
        }
    }

    /// Whether a cross-encoder is loaded.
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

impl std::fmt::Debug for RerankStatus {
    /// Identity and reason only: a pack path and never content. A cache state
    /// must never render a query or a passage.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Absent { reason } => formatter.debug_tuple("Absent").field(reason).finish(),
            Self::Unavailable { reason } => {
                formatter.debug_tuple("Unavailable").field(reason).finish()
            }
            Self::Ready { instance } => formatter
                .debug_struct("Ready")
                .field("variant_id", &instance.descriptor().variant_id)
                .finish(),
        }
    }
}

/// What one [`RerankPackLoader`] attempt found.
pub enum PackLoad {
    /// A typed absence: the pack is not installed, or is not a reranker.
    Absent(RerankAbsence),
    /// A loaded and parity-verified cross-encoder.
    Loaded(Arc<dyn CrossEncoderReranker>),
}

/// Loads one provisioned reranker pack.
///
/// The production implementation is [`RegistryRerankLoader`]; tests substitute
/// a counting or failing loader without ONNX Runtime (AGENTS §6).
pub trait RerankPackLoader: Send + Sync {
    /// Load the pack at `dir`. A missing pack is `Ok(PackLoad::Absent(..))`,
    /// never an error; a corrupt pack is a typed [`InferError`].
    fn load(&self, dir: &Path) -> Result<PackLoad, InferError>;
}

/// Loads a pack through the process provider registry (SPEC-0005-R13, R17).
pub struct RegistryRerankLoader<'a> {
    registry: &'a seeky_infer::ModelRegistry,
    session: SessionConfig,
}

impl<'a> RegistryRerankLoader<'a> {
    /// A loader that inspects, licenses, and parity-checks `dir` through
    /// `registry` with one session configuration.
    #[must_use]
    pub fn new(registry: &'a seeky_infer::ModelRegistry, session: SessionConfig) -> Self {
        Self { registry, session }
    }
}

impl RerankPackLoader for RegistryRerankLoader<'_> {
    fn load(&self, dir: &Path) -> Result<PackLoad, InferError> {
        match self.registry.load_rerank_pack(dir, &self.session)? {
            seeky_infer::RerankPackLoad::NoManifest => {
                Ok(PackLoad::Absent(RerankAbsence::NoManifest))
            }
            seeky_infer::RerankPackLoad::NotAReranker => {
                Ok(PackLoad::Absent(RerankAbsence::NotAReranker))
            }
            seeky_infer::RerankPackLoad::Loaded(instance) => Ok(PackLoad::Loaded(instance)),
        }
    }
}

/// The engine's one cross-encoder instance and its construction outcome.
///
/// The engine owns it beside the process-local score cache
/// (`seeky_search::RerankCache`): this type owns the *model*, the score cache
/// owns the *scores*. Both are process-local and never persisted (R47).
pub struct RerankerCache {
    pack: RerankPackConfig,
    key: Option<PathBuf>,
    status: RerankStatus,
    loads: u64,
}

impl RerankerCache {
    /// A cache for one configured pack. The default configuration names none.
    #[must_use]
    pub fn new(pack: RerankPackConfig) -> Self {
        Self {
            pack,
            key: None,
            status: RerankStatus::Absent {
                reason: RerankAbsence::NoPack,
            },
            loads: 0,
        }
    }

    /// The configured pack directory.
    #[must_use]
    pub fn pack(&self) -> &RerankPackConfig {
        &self.pack
    }

    /// The current construction outcome.
    #[must_use]
    pub fn status(&self) -> &RerankStatus {
        &self.status
    }

    /// The loaded instance, cloned for one pass.
    #[must_use]
    pub fn instance(&self) -> Option<Arc<dyn CrossEncoderReranker>> {
        self.status.instance()
    }

    /// How many pack loads this cache attempted (diagnostics and tests).
    #[must_use]
    pub const fn loads(&self) -> u64 {
        self.loads
    }

    /// Replace the configured pack and drop the current instance.
    pub fn configure(&mut self, pack: RerankPackConfig) {
        if self.pack != pack {
            self.pack = pack;
            self.invalidate();
        }
    }

    /// Drop the loaded instance or recorded failure so the next [`Self::ensure`]
    /// re-reads the pack (a catalog change, a variant switch, a reinstall).
    pub fn invalidate(&mut self) {
        self.key = None;
        self.status = RerankStatus::Absent {
            reason: RerankAbsence::NoPack,
        };
    }

    /// Construct the reranker once and reuse it.
    ///
    /// `enabled` is the ranking configuration's `rerank.enabled` (SPEC-0010
    /// §4.2): disabled construction is a typed no-op even with a pack named.
    /// A pack that is absent, is not a reranker, or fails to load is recorded
    /// and returned as a no-op/failure; a repeated call for the same pack
    /// returns the recorded outcome without loading again, so neither a query
    /// nor a keystroke can retry a broken pack.
    pub fn ensure(&mut self, enabled: bool, loader: &dyn RerankPackLoader) -> RerankStatus {
        if !enabled {
            self.status = RerankStatus::Absent {
                reason: RerankAbsence::Disabled,
            };
            self.key = None;
            return self.status.clone();
        }
        let Some(dir) = self.pack.dir.clone() else {
            self.status = RerankStatus::Absent {
                reason: RerankAbsence::NoPack,
            };
            self.key = None;
            return self.status.clone();
        };
        if self.key.as_ref() == Some(&dir) {
            return self.status.clone();
        }
        self.loads = self.loads.saturating_add(1);
        let status = match loader.load(&dir) {
            Ok(PackLoad::Loaded(instance)) => RerankStatus::Ready { instance },
            Ok(PackLoad::Absent(reason)) => RerankStatus::Absent { reason },
            Err(error) => RerankStatus::Unavailable {
                reason: RerankFailure::from_infer(&error),
            },
        };
        self.key = Some(dir);
        self.status = status.clone();
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{
        ActiveModelDescriptor, CancelToken, Modality, ModelRole, Precision, ProviderKind,
        RerankOptions,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    fn descriptor() -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: ModelRole::Rerank,
            id: "rerank/fixture".into(),
            revision: "r1".into(),
            component: "cross_encoder".into(),
            modality: Modality::Text,
            variant_id: "int8-cpu".into(),
            precision: Precision::Int8WeightOnly,
            provider: ProviderKind::Cpu,
            dimension: None,
            space_id: None,
            parity_group: Some("pg-rerank".into()),
            tokenizer_revision: Some("tok-v1".into()),
            preprocessing: "tok-v1".into(),
            sha256: "b".repeat(64),
        }
    }

    /// A cross-encoder whose scores are its identity, for pointer checks.
    struct FakeReranker {
        descriptor: ActiveModelDescriptor,
    }

    impl FakeReranker {
        fn new() -> Self {
            Self {
                descriptor: descriptor(),
            }
        }
    }

    impl CrossEncoderReranker for FakeReranker {
        fn descriptor(&self) -> &ActiveModelDescriptor {
            &self.descriptor
        }

        fn score_pairs(
            &self,
            _query: &str,
            passages: &[&str],
            _options: RerankOptions,
            _cancel: &CancelToken,
        ) -> Result<Vec<f32>, InferError> {
            Ok(passages.iter().map(|_| 0.5).collect())
        }
    }

    /// Counts loads and optionally fails; never touches the disk.
    struct CountingLoader {
        loads: AtomicU64,
        failure: Option<RerankFailure>,
        absence: Option<RerankAbsence>,
    }

    impl CountingLoader {
        fn ready() -> Self {
            Self {
                loads: AtomicU64::new(0),
                failure: None,
                absence: None,
            }
        }

        fn failing(reason: RerankFailure) -> Self {
            Self {
                loads: AtomicU64::new(0),
                failure: Some(reason),
                absence: None,
            }
        }

        fn absent(reason: RerankAbsence) -> Self {
            Self {
                loads: AtomicU64::new(0),
                failure: None,
                absence: Some(reason),
            }
        }
    }

    impl RerankPackLoader for CountingLoader {
        fn load(&self, _dir: &Path) -> Result<PackLoad, InferError> {
            self.loads.fetch_add(1, Ordering::SeqCst);
            if let Some(reason) = self.absence {
                return Ok(PackLoad::Absent(reason));
            }
            if let Some(reason) = self.failure {
                return Err(match reason {
                    RerankFailure::Parity => InferError::ParityFailed {
                        provider: ProviderKind::Cpu,
                        measured: 0.5,
                        required: 0.01,
                    },
                    _ => InferError::MissingAsset {
                        kind: seeky_core::AssetKind::ModelWeights,
                    },
                });
            }
            Ok(PackLoad::Loaded(Arc::new(FakeReranker::new())))
        }
    }

    // SPEC-0010-R48: no pack is a typed no-op, and it never consults a loader.
    #[test]
    fn no_pack_is_a_typed_no_op() {
        let loader = CountingLoader::ready();
        let mut cache = RerankerCache::new(RerankPackConfig::none());
        assert!(matches!(
            cache.ensure(true, &loader),
            RerankStatus::Absent {
                reason: RerankAbsence::NoPack
            }
        ));
        assert!(cache.instance().is_none());
        assert_eq!(loader.loads.load(Ordering::SeqCst), 0);
        assert_eq!(cache.loads(), 0);
    }

    // SPEC-0010-R48, SPEC-0010-R44: `rerank.enabled = false` is a no-op even
    // when a pack is configured.
    #[test]
    fn disabled_config_never_loads_a_pack() {
        let loader = CountingLoader::ready();
        let mut cache = RerankerCache::new(RerankPackConfig::new("pack"));
        assert!(matches!(
            cache.ensure(false, &loader),
            RerankStatus::Absent {
                reason: RerankAbsence::Disabled
            }
        ));
        assert_eq!(loader.loads.load(Ordering::SeqCst), 0);
    }

    // SPEC-0010-R48: a configured pack directory with no manifest is a typed
    // no-op, not a failure.
    #[test]
    fn absent_pack_is_recorded_as_an_absence() {
        let loader = CountingLoader::absent(RerankAbsence::NoManifest);
        let mut cache = RerankerCache::new(RerankPackConfig::new("pack"));
        assert!(matches!(
            cache.ensure(true, &loader),
            RerankStatus::Absent {
                reason: RerankAbsence::NoManifest
            }
        ));
        assert_eq!(loader.loads.load(Ordering::SeqCst), 1);
    }

    // SPEC-0010-R48, ADR-0027 decision 1: the loaded instance is constructed
    // once and handed to every pass.
    #[test]
    fn cached_instance_is_reused() {
        let loader = CountingLoader::ready();
        let mut cache = RerankerCache::new(RerankPackConfig::new("pack"));
        let first = cache.ensure(true, &loader);
        let second = cache.ensure(true, &loader);
        let (RerankStatus::Ready { instance: first }, RerankStatus::Ready { instance: second }) =
            (first, second)
        else {
            panic!("a ready loader loads a reranker");
        };
        assert!(Arc::ptr_eq(&first, &second), "the same instance is reused");
        assert_eq!(loader.loads.load(Ordering::SeqCst), 1);
        assert_eq!(cache.loads(), 1);
        assert!(cache.status().is_ready());
    }

    // SPEC-0010-R48: a pack failure is typed, and it is not retried on every
    // pass (a broken pack cannot stall each keystroke).
    #[test]
    fn failed_pack_is_typed_and_not_reloaded() {
        let loader = CountingLoader::failing(RerankFailure::Parity);
        let mut cache = RerankerCache::new(RerankPackConfig::new("pack"));
        assert!(matches!(
            cache.ensure(true, &loader),
            RerankStatus::Unavailable {
                reason: RerankFailure::Parity
            }
        ));
        assert!(matches!(
            cache.ensure(true, &loader),
            RerankStatus::Unavailable {
                reason: RerankFailure::Parity
            }
        ));
        assert_eq!(loader.loads.load(Ordering::SeqCst), 1);
        assert!(cache.instance().is_none());
    }

    // WP-4.8: a reinstall or catalog change re-reads the pack.
    #[test]
    fn invalidate_reloads_the_pack() {
        let loader = CountingLoader::ready();
        let mut cache = RerankerCache::new(RerankPackConfig::new("pack"));
        assert!(cache.ensure(true, &loader).is_ready());
        cache.invalidate();
        assert!(cache.instance().is_none());
        assert!(cache.ensure(true, &loader).is_ready());
        assert_eq!(loader.loads.load(Ordering::SeqCst), 2);
    }

    // SPEC-0005-R9: a pack path never appears in the cache's Debug output.
    #[test]
    fn cache_debug_has_no_pack_path() {
        let loader = CountingLoader::ready();
        let mut cache = RerankerCache::new(RerankPackConfig::new("private-pack-dir"));
        let status = cache.ensure(true, &loader);
        let debug = format!("{status:?}");
        assert!(!debug.contains("private-pack-dir"), "{debug}");
        assert!(debug.contains("int8-cpu"), "{debug}");
    }
}
