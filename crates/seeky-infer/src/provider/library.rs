//! EP library resolution and the typed provider error (SPEC-0012-R2, §5.9,
//! §5.13).
//!
//! The provider layer never reads or mutates the process environment and never
//! scans an installation: a release build resolves every library inside the
//! app-controlled asset cache, and a development override is honoured only
//! when the caller passed one explicitly.

use super::ProviderError;
use seeky_core::ProviderId;
use std::path::{Path, PathBuf};

/// Which library rules apply to this build (SPEC-0012-R2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LibraryPolicy {
    /// Release: only the asset cache is acceptable.
    Release,
    /// Debug/bench: an explicit caller-supplied override is also acceptable.
    Development,
}

impl LibraryPolicy {
    /// The policy of the running build.
    pub(crate) const fn current() -> Self {
        if cfg!(debug_assertions) {
            Self::Development
        } else {
            Self::Release
        }
    }
}

/// The app-controlled asset cache: the only place a release build loads ORT and
/// EP libraries from (SPEC-0013's asset-cache layout).
#[derive(Clone, Debug)]
pub(crate) struct AssetCache {
    root: PathBuf,
}

impl AssetCache {
    /// A cache rooted at `root`; the provider store lives in `root/providers/`.
    pub(crate) fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Derive the asset cache from the ORT graph-optimization cache directory
    /// (`<data-dir>/cache/ort/`), whose parent is the app cache root.
    pub(crate) fn from_ort_cache(cache_dir: &Path) -> Self {
        Self::new(
            cache_dir
                .parent()
                .map_or_else(|| cache_dir.to_path_buf(), Path::to_path_buf),
        )
    }

    /// Cache root.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/providers/`.
    pub(crate) fn provider_dir(&self) -> PathBuf {
        self.root.join("providers")
    }

    /// The EP library the installer places for `id` (SPEC-0012 §5.11).
    pub(crate) fn ep_library_path(&self, id: ProviderId) -> PathBuf {
        self.provider_dir().join("libs").join(format!(
            "{}-{}-{}.{}",
            id.kind.label(),
            id.supplier.label(),
            id.device_index,
            std::env::consts::DLL_EXTENSION
        ))
    }

    /// Persisted measurement table (§5.4).
    pub(crate) fn measurements_path(&self) -> PathBuf {
        self.provider_dir().join("measurements.json")
    }

    /// Persisted GPU-tier offer state (R10).
    pub(crate) fn gpu_tier_path(&self) -> PathBuf {
        self.provider_dir().join("gpu_tier.json")
    }

    /// Resolve the library path for `id` under `policy`.
    ///
    /// `explicit` is the caller's development override (`SEEKY_EP_LIB`,
    /// read by `EngineConfig`/`seeky-bench`, never here). It is honoured only
    /// in a development build and only when it is absolute; in a release build
    /// a candidate outside the cache is refused (SPEC-0012-R2).
    pub(crate) fn resolve_library(
        &self,
        id: ProviderId,
        explicit: Option<&Path>,
        policy: LibraryPolicy,
    ) -> Result<PathBuf, ProviderError> {
        // A frozen provider has no installable runtime: even a library already
        // in the cache, or a development override, is refused before a session
        // (SPEC-0012-R23).
        if id.kind.frozen_refusal().is_some() {
            return Err(ProviderError::Library);
        }
        let cached = self.ep_library_path(id);
        let Some(override_path) = explicit else {
            return Ok(cached);
        };
        if !override_path.is_absolute() {
            return Err(ProviderError::Library);
        }
        match policy {
            LibraryPolicy::Development => Ok(override_path.to_path_buf()),
            LibraryPolicy::Release => {
                if override_path.starts_with(&self.root) {
                    Ok(override_path.to_path_buf())
                } else {
                    Err(ProviderError::Library)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{EpSupplier, ProviderKind};

    fn npu() -> ProviderId {
        ProviderId {
            kind: ProviderKind::OpenVino,
            supplier: EpSupplier::Native,
            device_index: 0,
        }
    }

    fn cache() -> (crate::test_support::TestDir, AssetCache) {
        let dir = crate::test_support::TestDir::new("asset-cache");
        let cache = AssetCache::new(dir.path());
        (dir, cache)
    }

    // SPEC-0012-R2
    #[test]
    fn ep_library_loads_from_asset_cache_in_release() {
        let (_dir, cache) = cache();
        let resolved = cache
            .resolve_library(npu(), None, LibraryPolicy::Release)
            .expect("cache path resolves");
        assert_eq!(resolved, cache.ep_library_path(npu()));
        assert!(resolved.starts_with(cache.root()));
        assert!(
            resolved
                .to_string_lossy()
                .starts_with(cache.root().to_string_lossy().as_ref())
        );
        assert!(resolved.is_absolute(), "the cache path is absolute");
    }

    // SPEC-0012-R2
    #[test]
    fn release_build_rejects_library_path_outside_asset_cache() {
        let (_dir, cache) = cache();
        let outside = std::env::temp_dir()
            .join("seeky-elsewhere")
            .join("onnxruntime.dll");
        assert!(outside.is_absolute());
        let refused = cache.resolve_library(npu(), Some(&outside), LibraryPolicy::Release);
        assert!(matches!(refused, Err(ProviderError::Library)));
        // The refusal maps onto an existing SPEC-0005 error, with no new
        // variant (SPEC-0012 §5.9).
        let mapped = refused
            .expect_err("refused")
            .into_infer(ProviderKind::OpenVino);
        assert!(matches!(
            mapped,
            seeky_core::InferError::ProviderUnavailable {
                provider: ProviderKind::OpenVino
            }
        ));
        // A relative candidate is never acceptable, in any build.
        assert!(matches!(
            cache.resolve_library(
                npu(),
                Some(Path::new("vendor/onnxruntime.dll")),
                LibraryPolicy::Release
            ),
            Err(ProviderError::Library)
        ));
    }

    // SPEC-0012-R2, §5.13
    #[test]
    fn dev_override_is_read_only_when_configured() {
        let (_dir, cache) = cache();
        // Not configured: the cache path, never a scan of an installation.
        assert_eq!(
            cache
                .resolve_library(npu(), None, LibraryPolicy::Development)
                .expect("cache"),
            cache.ep_library_path(npu())
        );
        // Configured explicitly: honoured in a development build.
        let explicit = cache.provider_dir().join("dev").join("openvino.dll");
        assert_eq!(
            cache
                .resolve_library(npu(), Some(&explicit), LibraryPolicy::Development)
                .expect("override"),
            explicit
        );
        // The same override is refused by a release build when it lies outside
        // the cache (R2).
        let outside = std::env::temp_dir().join("seeky-dev").join("openvino.dll");
        assert!(matches!(
            cache.resolve_library(npu(), Some(&outside), LibraryPolicy::Release),
            Err(ProviderError::Library)
        ));
    }

    // SPEC-0012-R2
    #[test]
    fn provider_init_never_mutates_process_environment() {
        const NAMES: [&str; 4] = [
            "PATH",
            "ORT_DYLIB_PATH",
            "LD_LIBRARY_PATH",
            "DYLD_LIBRARY_PATH",
        ];
        let before: Vec<Option<std::ffi::OsString>> = NAMES.iter().map(std::env::var_os).collect();
        let (_dir, cache) = cache();
        let _ = cache
            .resolve_library(npu(), None, LibraryPolicy::Release)
            .expect("resolve");
        let _ = cache.ep_library_path(npu());
        let after: Vec<Option<std::ffi::OsString>> = NAMES.iter().map(std::env::var_os).collect();
        assert_eq!(before, after, "provider init touched the environment");
    }
}
