//! Physical WebGPU choices. The current adapter-aware pack is Windows-only:
//! Windows adapter keys stay in the engine and runtime; the desktop receives
//! names and opaque, temporary choice tokens. Other platforms return no
//! choices and keep the system-selected Vulkan/Metal adapter.

use seeky_core::{GpuInfo, InferError, ProviderKind};
use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone)]
pub struct WebGpuAdapterChoice {
    pub(crate) luid: u64,
    key: String,
    gpu: GpuInfo,
}

impl WebGpuAdapterChoice {
    pub fn private_key(&self) -> &str {
        &self.key
    }

    pub fn gpu(&self) -> &GpuInfo {
        &self.gpu
    }
}

pub(crate) fn choices(library: Option<&Path>) -> Vec<WebGpuAdapterChoice> {
    let Some(library) = library else {
        return Vec::new();
    };
    #[cfg(windows)]
    {
        let _guard = crate::webgpu::session_lock();
        let Ok(runtime) = crate::session::runtime() else {
            return Vec::new();
        };
        let env = runtime.environment();
        if crate::webgpu::registered(env, library).is_err() {
            return Vec::new();
        }
        let candidates: Vec<_> = env
            .devices()
            .filter_map(|device| selectable_adapter_luid(&device))
            .collect();
        windows_adapters::choices()
            .unwrap_or_default()
            .into_iter()
            .filter(|adapter| {
                candidates
                    .iter()
                    .filter(|luid| **luid == adapter.luid)
                    .count()
                    == 1
            })
            .collect()
    }

    #[cfg(not(windows))]
    {
        let _ = library;
        Vec::new()
    }
}

#[derive(Default)]
pub(crate) enum WebGpuSelection {
    #[default]
    Automatic,
    Selected(WebGpuAdapterChoice),
    Unavailable,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(key: &str, luid: u64) -> WebGpuAdapterChoice {
        WebGpuAdapterChoice {
            key: key.to_owned(),
            luid,
            gpu: GpuInfo {
                vendor: seeky_core::GpuVendor::Nvidia,
                is_discrete: true,
                device_index: 0,
                device_name: Some("GPU fixture".to_string()),
                driver_version: None,
            },
        }
    }

    #[test]
    fn gpu_preference_resolves_after_inventory_reorder() {
        let before = vec![adapter("other", 17), adapter("chosen", 42)];
        let after = vec![adapter("chosen", 105), adapter("other", 97)];
        assert_eq!(
            WebGpuSelection::resolve(Some("chosen"), before)
                .luid()
                .unwrap(),
            Some(42)
        );
        assert_eq!(
            WebGpuSelection::resolve(Some("chosen"), after)
                .luid()
                .unwrap(),
            Some(105)
        );
    }

    #[test]
    fn unavailable_explicit_gpu_uses_cpu_without_trying_another_adapter() {
        let selection = WebGpuSelection::resolve(Some("removed"), vec![adapter("other", 17)]);
        assert!(matches!(
            selection.luid(),
            Err(InferError::ProviderUnavailable {
                provider: ProviderKind::WebGpu
            })
        ));
        assert!(selection.selected_gpu().is_none());
    }

    #[test]
    fn adapter_calibration_does_not_cross_gpu_or_driver() {
        let left = WebGpuSelection::Selected(adapter("first", 17));
        let right = WebGpuSelection::Selected(adapter("second", 42));
        let automatic = WebGpuSelection::Automatic.measurement_fingerprint("host".into());
        let first = left.measurement_fingerprint("host".into());
        assert_ne!(first, automatic);
        assert_ne!(first, right.measurement_fingerprint("host".into()));
        assert_eq!(first, left.measurement_fingerprint("host".into()));
        assert!(!first.contains("first"));
        let mut same_card = adapter("first", 99);
        same_card.gpu.driver_version = Some("31.0.1".into());
        let known =
            WebGpuSelection::Selected(same_card.clone()).measurement_fingerprint("host".into());
        assert_ne!(
            known, first,
            "an unknown driver cannot reuse a known calibration"
        );
        same_card.luid = 105;
        assert_eq!(
            known,
            WebGpuSelection::Selected(same_card.clone()).measurement_fingerprint("host".into())
        );
        same_card.gpu.driver_version = Some("31.0.2".into());
        assert_ne!(
            known,
            WebGpuSelection::Selected(same_card).measurement_fingerprint("host".into())
        );
    }
}

impl WebGpuSelection {
    pub(crate) fn resolve(key: Option<&str>, choices: Vec<WebGpuAdapterChoice>) -> Self {
        match key {
            None => Self::Automatic,
            Some(key) => choices
                .into_iter()
                .find(|choice| choice.private_key() == key)
                .map(Self::Selected)
                .unwrap_or(Self::Unavailable),
        }
    }

    pub(crate) fn luid(&self) -> crate::Result<Option<u64>> {
        match self {
            Self::Automatic => Ok(None),
            Self::Selected(choice) => Ok(Some(choice.luid)),
            Self::Unavailable => Err(InferError::ProviderUnavailable {
                provider: ProviderKind::WebGpu,
            }),
        }
    }

    pub(crate) fn selected_gpu(&self) -> Option<&GpuInfo> {
        match self {
            Self::Selected(choice) => Some(choice.gpu()),
            Self::Automatic | Self::Unavailable => None,
        }
    }

    pub(crate) fn measurement_fingerprint(&self, automatic_fingerprint: String) -> String {
        static PROCESS_SCOPE: OnceLock<u64> = OnceLock::new();
        match self {
            Self::Automatic => automatic_fingerprint,
            Self::Selected(choice) => {
                use sha2::{Digest, Sha256};
                use std::hash::{BuildHasher, RandomState};
                let driver = choice.gpu().driver_version.clone().unwrap_or_else(|| {
                    let scope = PROCESS_SCOPE
                        .get_or_init(|| RandomState::new().hash_one("WebGPU calibration"));
                    format!("unknown-driver/{scope}")
                });
                let scoped = Sha256::digest(format!("{driver}/{}", choice.private_key()));
                format!("{automatic_fingerprint}/adapter/v2/{scoped:x}")
            }
            Self::Unavailable => format!("{automatic_fingerprint}/unavailable-adapter"),
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // Audited Windows and ONNX Runtime adapter metadata queries.
mod windows_adapters;

#[cfg(windows)]
pub(crate) use windows_adapters::selectable_adapter_luid;

#[cfg(not(windows))]
pub(crate) fn selectable_adapter_luid(_: &ort::device::Device<'_>) -> Option<u64> {
    None
}
