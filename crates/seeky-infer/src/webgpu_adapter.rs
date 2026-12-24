//! Physical WebGPU choices owned by the optional adapter-aware pack.
//!
//! The pack enumerates the adapters the runtime will use and returns a private
//! identity per adapter. Windows keeps the LUID binding and PnP-key persistence;
//! Linux binds the Vulkan `deviceUUID` and refreshes the `driverUUID` at each
//! start. The desktop receives names and opaque, temporary choice tokens only.

use seeky_core::{GpuInfo, InferError, ProviderKind};
use std::path::Path;
use std::sync::OnceLock;

/// The private identity a session uses to bind one physical adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AdapterBinding {
    /// Windows: the adapter LUID, verified by the native D3D12 device.
    /// Constructed by the Windows inventory; allowed unused on Linux builds.
    #[allow(dead_code)]
    WindowsLuid(u64),
    /// Linux: the Vulkan physical-device and driver UUIDs. Constructed by the
    /// Linux runtime enumeration; allowed unused on Windows builds.
    #[allow(dead_code)]
    VulkanUuid { device: [u8; 16], driver: [u8; 16] },
}

#[derive(Clone)]
pub struct WebGpuAdapterChoice {
    binding: AdapterBinding,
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

    pub(crate) fn binding(&self) -> AdapterBinding {
        self.binding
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
            .filter(|adapter| match adapter.binding() {
                AdapterBinding::WindowsLuid(luid) => {
                    candidates
                        .iter()
                        .filter(|candidate| **candidate == luid)
                        .count()
                        == 1
                }
                AdapterBinding::VulkanUuid { .. } => false,
            })
            .collect()
    }

    #[cfg(target_os = "linux")]
    {
        let _guard = crate::webgpu::session_lock();
        let Ok(runtime) = crate::session::runtime() else {
            return Vec::new();
        };
        if crate::webgpu::registered(runtime.environment(), library).is_err() {
            return Vec::new();
        }
        linux_adapters::choices(library)
    }

    #[cfg(not(any(windows, target_os = "linux")))]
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
            binding: AdapterBinding::WindowsLuid(luid),
            gpu: GpuInfo {
                vendor: seeky_core::GpuVendor::Nvidia,
                is_discrete: true,
                device_index: 0,
                device_name: Some("GPU fixture".to_string()),
                driver_version: None,
            },
        }
    }

    fn vulkan_adapter(
        key: &str,
        device: [u8; 16],
        driver: [u8; 16],
        driver_version: Option<&str>,
    ) -> WebGpuAdapterChoice {
        WebGpuAdapterChoice {
            key: key.to_owned(),
            binding: AdapterBinding::VulkanUuid { device, driver },
            gpu: GpuInfo {
                vendor: seeky_core::GpuVendor::Nvidia,
                is_discrete: true,
                device_index: 0,
                device_name: Some("Vulkan fixture".to_string()),
                driver_version: driver_version.map(str::to_owned),
            },
        }
    }

    #[test]
    fn gpu_preference_resolves_after_inventory_reorder() {
        let before = vec![adapter("other", 17), adapter("chosen", 42)];
        let after = vec![adapter("chosen", 105), adapter("other", 97)];
        assert_eq!(
            WebGpuSelection::resolve(Some("chosen"), before)
                .binding()
                .unwrap(),
            Some(AdapterBinding::WindowsLuid(42))
        );
        assert_eq!(
            WebGpuSelection::resolve(Some("chosen"), after)
                .binding()
                .unwrap(),
            Some(AdapterBinding::WindowsLuid(105))
        );
    }

    #[test]
    fn unavailable_explicit_gpu_uses_cpu_without_trying_another_adapter() {
        let selection = WebGpuSelection::resolve(Some("removed"), vec![adapter("other", 17)]);
        assert!(matches!(
            selection.binding(),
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
        same_card.binding = AdapterBinding::WindowsLuid(105);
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

    #[test]
    fn linux_driver_update_keeps_the_saved_device_and_resets_calibration() {
        let old = vulkan_adapter("card", [7; 16], [1; 16], Some("vulkan-1"));
        // The opaque driver-version string can stay the same while the Vulkan
        // driver UUID changes: the UUID alone must reset calibration.
        let new = vulkan_adapter("card", [7; 16], [2; 16], Some("vulkan-1"));
        assert_eq!(old.private_key(), new.private_key());
        let selection = WebGpuSelection::resolve(Some("card"), vec![new.clone()]);
        assert_eq!(
            selection.binding().unwrap(),
            Some(AdapterBinding::VulkanUuid {
                device: [7; 16],
                driver: [2; 16],
            })
        );
        assert_ne!(
            WebGpuSelection::Selected(old).measurement_fingerprint("host".into()),
            WebGpuSelection::Selected(new).measurement_fingerprint("host".into()),
            "a driver UUID change must not reuse the previous calibration"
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

    pub(crate) fn binding(&self) -> crate::Result<Option<AdapterBinding>> {
        match self {
            Self::Automatic => Ok(None),
            Self::Selected(choice) => Ok(Some(choice.binding())),
            Self::Unavailable => Err(InferError::ProviderUnavailable {
                provider: ProviderKind::WebGpu,
            }),
        }
    }

    /// The memory of the card that a session would use (SPEC-0012-R68); `None`
    /// where the system does not tell.
    pub(crate) fn card_memory(&self) -> Option<crate::provider::device_memory::CardMemory> {
        #[cfg(windows)]
        {
            let chosen = match self.binding().ok()? {
                None => None,
                Some(AdapterBinding::WindowsLuid(luid)) => Some(luid),
                Some(AdapterBinding::VulkanUuid { .. }) => return None,
            };
            windows_adapters::card_memory(chosen)
        }
        #[cfg(not(windows))]
        None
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
                // Windows scopes by the LUID key and driver version. Linux must
                // also reset when the Vulkan driver UUID changes, even if the
                // opaque driver-version string does not; the saved key stays
                // device-only, so a driver update keeps the selection.
                let driver_scope = match choice.binding() {
                    AdapterBinding::WindowsLuid(_) => driver,
                    AdapterBinding::VulkanUuid {
                        driver: driver_uuid,
                        ..
                    } => {
                        let uuid: String =
                            driver_uuid
                                .iter()
                                .fold(String::with_capacity(32), |mut out, byte| {
                                    out.push_str(&format!("{byte:02x}"));
                                    out
                                });
                        format!("{driver}/{uuid}")
                    }
                };
                let scoped = Sha256::digest(format!("{driver_scope}/{}", choice.private_key()));
                format!("{automatic_fingerprint}/adapter/v2/{scoped:x}")
            }
            Self::Unavailable => format!("{automatic_fingerprint}/unavailable-adapter"),
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // Audited Windows and ONNX Runtime adapter metadata queries.
mod windows_adapters;

#[cfg(target_os = "linux")]
#[allow(unsafe_code)] // Audited dynamic loading of the adapter-aware Linux pack export.
mod linux_adapters;

#[cfg(windows)]
pub(crate) use windows_adapters::selectable_adapter_luid;

#[cfg(not(windows))]
pub(crate) fn selectable_adapter_luid(_: &ort::device::Device<'_>) -> Option<u64> {
    None
}
