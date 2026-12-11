//! ONNX Runtime's native WebGPU execution provider (SPEC-0012 R39+).
//!
//! The provider ships as an EP plugin library (`onnxruntime_providers_webgpu`
//! on Windows, `libonnxruntime_providers_webgpu` on Linux/macOS) and is
//! registered once per process through the ONNX Runtime environment. Sessions
//! attach the discovered EP device with `SessionBuilder::with_devices`; the
//! provider keeps the CPU execution provider as its fallback for graph nodes
//! the WebGPU kernels do not implement, so a session is never all-or-nothing
//! at the graph level. Parity-on-load (SPEC-0005-R17) still decides whether the
//! measured output may serve.
//!
//! No `PATH`, `ORT_DYLIB_PATH`, or loader-path variable is read or mutated:
//! the plugin is named by an absolute path inside the asset cache (R2).

use crate::Result;
use crate::webgpu_adapter::AdapterBinding;
use ort::device::Device;
use ort::environment::Environment;
use ort::memory::DeviceType;
use ort::session::builder::SessionBuilder;
use seeky_core::{InferError, Os, ProviderKind, ProviderRefusal};
use std::path::Path;

/// ONNX Runtime's WebGPU execution-provider name, as reported by
/// `OrtEpDevice_EpName`.
pub(crate) const EP_NAME: &str = "WebGpuExecutionProvider";

/// Registration name used with `RegisterExecutionProviderLibrary`.
const REGISTRATION_NAME: &str = "webgpu";
const REQUIRE_SELECTED_ADAPTER: &str = "WebGpuExecutionProvider.seekyUseEpAdapter";
/// Dawn backend the WebGPU provider uses on this platform.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WebGpuBackend {
    /// Direct3D 12 on Windows.
    D3d12,
    /// Vulkan on Linux.
    Vulkan,
    /// Metal on macOS.
    Metal,
}

impl WebGpuBackend {
    /// The backend for the current platform, or `None` when WebGPU is not
    /// supported there.
    pub(crate) fn current() -> Option<Self> {
        if cfg!(target_os = "windows") {
            Some(Self::D3d12)
        } else if cfg!(target_os = "linux") {
            Some(Self::Vulkan)
        } else if cfg!(target_os = "macos") {
            Some(Self::Metal)
        } else {
            None
        }
    }

    /// Value of the provider's `dawnBackendType` option.
    pub(crate) fn option_value(self) -> &'static str {
        match self {
            Self::D3d12 => "D3D12",
            Self::Vulkan => "Vulkan",
            Self::Metal => "Metal",
        }
    }
}

/// Whether the WebGPU execution provider is offered on this platform and
/// architecture in 1.0. The plugin also builds for Windows arm64 and Linux
/// arm64, but they are not offered until the WP-5.11 gate runs there
/// (ADR-0053 decision 4).
pub(crate) fn supported(os: Os, arch: seeky_core::Arch) -> bool {
    matches!(
        (os, arch),
        (Os::Windows | Os::Linux, seeky_core::Arch::X86_64)
            | (Os::MacOs, seeky_core::Arch::Aarch64)
    )
}

/// Whether the current process can offer WebGPU at all.
pub(crate) fn supported_here() -> bool {
    WebGpuBackend::current().is_some()
}

/// Process-wide lock serializing WebGPU EP registration and session creation so
/// concurrent threads never race inside Dawn's D3D12/Vulkan/Metal device
/// initialization or teardown.
pub(crate) fn session_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Register the plugin once per process on success. A failed registration is
/// not permanently cached so a subsequent repair or pack install can succeed
/// without restarting the process.
pub(crate) fn registered(env: &Environment, library: &Path) -> Result<()> {
    static REGISTERED: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
    let mut done = REGISTERED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *done {
        return Ok(());
    }
    env.register_ep_library(REGISTRATION_NAME, library)
        .map_err(|error| {
            crate::session::log_ort_error("register_ep_library", ProviderKind::WebGpu, &error);
            InferError::ProviderUnavailable {
                provider: ProviderKind::WebGpu,
            }
        })?;
    *done = true;
    Ok(())
}

/// Session options for the WebGPU provider (R44).
///
/// Every platform sets the platform backend and the high-performance adapter
/// preference. The adapter-aware Windows pack adds the verified physical LUID
/// and the Linux pack adds the verified Vulkan UUID pair through
/// [`configure`]; a stock pack keeps Automatic.
/// `None` means the platform has no WebGPU backend.
pub(crate) fn options(device_index: u8) -> Option<Vec<(String, String)>> {
    let backend = WebGpuBackend::current()?;
    let mut options = vec![
        (
            format!("{EP_NAME}.dawnBackendType"),
            backend.option_value().to_string(),
        ),
        (
            format!("{EP_NAME}.powerPreference"),
            "high-performance".to_string(),
        ),
    ];
    if device_index > 0 {
        options.push((format!("{EP_NAME}.adapterIndex"), device_index.to_string()));
    }
    Some(options)
}

/// Attach the WebGPU EP device to one session under construction.
///
/// The plugin accepts exactly one ORT EP device. On Windows, an explicit LUID
/// binds and verifies the physical D3D12 adapter; on Linux, an explicit
/// device/driver UUID pair binds and verifies the Vulkan adapter. Without a
/// binding, Dawn selects the physical adapter using the platform backend and
/// the high-performance preference. The CPU provider stays enabled for
/// unsupported nodes.
pub(crate) fn configure(
    builder: SessionBuilder,
    env: &Environment,
    library: &Path,
    binding: Option<&AdapterBinding>,
) -> Result<SessionBuilder> {
    registered(env, library)?;
    let devices = match binding {
        Some(AdapterBinding::WindowsLuid(luid)) => [matching_adapter(
            env.devices(),
            *luid,
            crate::webgpu_adapter::selectable_adapter_luid,
        )
        .ok_or(InferError::ProviderUnavailable {
            provider: ProviderKind::WebGpu,
        })?],
        Some(AdapterBinding::VulkanUuid { .. }) | None => {
            webgpu_session_devices(env.devices(), is_webgpu_gpu)?
        }
    };
    let mut options = options(0).ok_or(InferError::ProviderUnavailable {
        provider: ProviderKind::WebGpu,
    })?;
    if let Some(binding) = binding {
        options.extend(binding_options(binding));
    }
    builder
        .with_devices(devices, Some(&options))
        .map_err(|error| {
            crate::session::log_ort_error("with_devices", ProviderKind::WebGpu, &error);
            InferError::ProviderUnavailable {
                provider: ProviderKind::WebGpu,
            }
        })
}

/// The provider options that bind a physical adapter in the adapter-aware pack.
fn binding_options(binding: &AdapterBinding) -> Vec<(String, String)> {
    match binding {
        AdapterBinding::WindowsLuid(_) => {
            vec![(REQUIRE_SELECTED_ADAPTER.to_owned(), "1".to_owned())]
        }
        AdapterBinding::VulkanUuid { device, driver } => vec![
            (format!("{EP_NAME}.seekyAdapterUuid"), hex_uuid(device)),
            (
                format!("{EP_NAME}.seekyAdapterDriverUuid"),
                hex_uuid(driver),
            ),
        ],
    }
}

fn hex_uuid(uuid: &[u8; 16]) -> String {
    let mut out = String::with_capacity(32);
    for byte in uuid {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub(crate) fn is_webgpu_gpu(device: &Device<'_>) -> bool {
    device.ep().is_ok_and(|name| name == EP_NAME)
        && device.hardware_device().ty() == DeviceType::GPU
}

fn matching_adapter<T>(
    devices: impl IntoIterator<Item = T>,
    requested_luid: u64,
    luid: impl Fn(&T) -> Option<u64>,
) -> Option<T> {
    let mut matches = devices
        .into_iter()
        .filter(|device| luid(device) == Some(requested_luid));
    let device = matches.next()?;
    matches.next().is_none().then_some(device)
}

fn webgpu_session_devices<T>(
    mut devices: impl Iterator<Item = T>,
    is_webgpu_gpu: impl FnMut(&T) -> bool,
) -> Result<[T; 1]> {
    devices
        .find(is_webgpu_gpu)
        .map(|device| [device])
        .ok_or(InferError::ProviderUnavailable {
            provider: ProviderKind::WebGpu,
        })
}

/// The provider-layer refusal for a machine that cannot run WebGPU.
pub(crate) fn refusal(os: Os, arch: seeky_core::Arch, has_gpu: bool) -> Option<ProviderRefusal> {
    if !supported(os, arch) || !has_gpu {
        Some(ProviderRefusal::NotPresent)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_gpu_device_match_is_independent_of_ort_enumeration_order() {
        let devices = [(7, true), (31, false), (19, true)];
        assert_eq!(
            matching_adapter(devices, 19, |&(luid, capable)| capable.then_some(luid)),
            Some((19, true))
        );
        assert_eq!(
            matching_adapter(devices, 31, |&(luid, capable)| capable.then_some(luid)),
            None
        );
        assert_eq!(
            matching_adapter([(19, true), (19, true)], 19, |&(luid, capable)| {
                capable.then_some(luid)
            }),
            None
        );
    }

    // SPEC-0012-R44
    #[test]
    fn explicit_adapter_passes_platform_binding_options() {
        let windows = binding_options(&AdapterBinding::WindowsLuid(42));
        assert!(windows.contains(&(REQUIRE_SELECTED_ADAPTER.to_string(), "1".to_string())));
        let vulkan = binding_options(&AdapterBinding::VulkanUuid {
            device: [0xab; 16],
            driver: [0xcd; 16],
        });
        assert_eq!(vulkan.len(), 2);
        assert!(vulkan.iter().all(|(_, value)| value.len() == 32));
        assert!(
            vulkan
                .iter()
                .any(|(key, value)| key.ends_with(".seekyAdapterUuid")
                    && value.as_str() == "ab".repeat(16))
        );
        assert!(vulkan.iter().any(|(key, value)| {
            key.ends_with(".seekyAdapterDriverUuid") && value.as_str() == "cd".repeat(16)
        }));
    }

    // SPEC-0012-R44
    #[test]
    fn linux_adapter_binding_requires_device_and_driver_uuid() {
        let vulkan = binding_options(&AdapterBinding::VulkanUuid {
            device: [3; 16],
            driver: [4; 16],
        });
        assert_eq!(vulkan.len(), 2, "both UUIDs are always sent together");
        assert!(
            vulkan.iter().all(|(key, _)| key.starts_with(EP_NAME)),
            "the public EP prefix lets ORT store the option for the plugin"
        );
    }

    // SPEC-0012-R44
    #[test]
    fn webgpu_session_attaches_one_ep_device_on_a_multi_gpu_host() {
        let devices = ["cpu", "first-webgpu-device", "second-webgpu-device"];
        let selected = webgpu_session_devices(devices.into_iter(), |device| *device != "cpu")
            .expect("one WebGPU device is sufficient");
        assert_eq!(selected, ["first-webgpu-device"]);
    }

    // SPEC-0012-R40
    #[test]
    fn webgpu_is_supported_on_the_shipped_platforms() {
        assert!(supported(Os::Windows, seeky_core::Arch::X86_64));
        assert!(supported(Os::Linux, seeky_core::Arch::X86_64));
        assert!(supported(Os::MacOs, seeky_core::Arch::Aarch64));
        assert!(!supported(Os::MacOs, seeky_core::Arch::X86_64));
        assert!(!supported(Os::Other, seeky_core::Arch::X86_64));
        assert!(
            !supported(Os::Windows, seeky_core::Arch::Aarch64),
            "Windows arm64 is not offered in 1.0"
        );
        assert!(
            !supported(Os::Linux, seeky_core::Arch::Aarch64),
            "Linux arm64 is not offered in 1.0"
        );
    }

    // SPEC-0012-R44
    #[test]
    fn ep_options_use_the_platform_backend_and_high_performance() {
        let Some(first) = options(0) else {
            return;
        };
        let backend = WebGpuBackend::current()
            .expect("current platform")
            .option_value();
        assert!(first.contains(&(format!("{EP_NAME}.dawnBackendType"), backend.to_string())));
        assert!(first.contains(&(
            format!("{EP_NAME}.powerPreference"),
            "high-performance".to_string()
        )));
        assert!(
            first.iter().all(|(key, _)| !key.contains("adapterIndex")),
            "the first adapter is the default"
        );
        assert!(
            first
                .iter()
                .all(|(key, _)| !key.contains("precision") && !key.contains("validationMode")),
            "no option changes the model, precision, or parity"
        );
        let multi = options(2).expect("multi-GPU options");
        assert!(multi.contains(&(format!("{EP_NAME}.adapterIndex"), "2".to_string())));
    }

    // SPEC-0012-R41
    #[test]
    fn webgpu_refuses_a_machine_without_a_gpu() {
        assert_eq!(
            refusal(Os::Windows, seeky_core::Arch::X86_64, false),
            Some(ProviderRefusal::NotPresent)
        );
        assert_eq!(refusal(Os::Windows, seeky_core::Arch::X86_64, true), None);
    }
}
