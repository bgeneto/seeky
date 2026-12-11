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
fn registered(env: &Environment, library: &Path) -> Result<()> {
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
/// The platform backend and high-performance adapter preference are the only
/// knobs in 1.0; the first adapter is the default. `None` means the platform has
/// no WebGPU backend.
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
/// The plugin accepts exactly one ORT EP device. Dawn selects the physical
/// adapter independently using the provider options. The CPU provider stays
/// enabled for unsupported nodes.
pub(crate) fn configure(
    builder: SessionBuilder,
    env: &Environment,
    library: &Path,
    device_index: u8,
) -> Result<SessionBuilder> {
    registered(env, library)?;
    let devices = webgpu_session_devices(env.devices(), |device| {
        device.ep().is_ok_and(|name| name == EP_NAME)
            && device.hardware_device().ty() == DeviceType::GPU
    })?;
    let options = options(device_index).ok_or(InferError::ProviderUnavailable {
        provider: ProviderKind::WebGpu,
    })?;
    builder
        .with_devices(devices, Some(&options))
        .map_err(|error| {
            crate::session::log_ort_error("with_devices", ProviderKind::WebGpu, &error);
            InferError::ProviderUnavailable {
                provider: ProviderKind::WebGpu,
            }
        })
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
