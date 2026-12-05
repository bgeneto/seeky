//! Bounded, in-process platform GPU enumeration (SPEC-0012-R3, R61).
//!
//! Reports public hardware identifiers only (`vendor`, `is_discrete`,
//! `device_index`, `device_name`, `driver_version`). Never reads user files,
//! environment variables, or network endpoints, and never records serial
//! numbers or paths.

use seeky_core::{GpuInfo, GpuVendor};

/// Raw adapter fields extracted from an OS enumeration API before
/// normalization and software-adapter filtering.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RawGpuAdapter {
    pub(crate) vendor_id: u32,
    pub(crate) device_id: u32,
    pub(crate) dedicated_video_memory: u64,
    pub(crate) is_software: bool,
    pub(crate) description: String,
    pub(crate) driver_version: Option<String>,
}

/// Map a PCI vendor ID to [`GpuVendor`].
pub(crate) fn vendor_from_pci_id(vendor_id: u32) -> GpuVendor {
    match vendor_id {
        0x10DE => GpuVendor::Nvidia,
        0x1002 | 0x1022 => GpuVendor::Amd,
        0x8086 => GpuVendor::Intel,
        0x106B => GpuVendor::Apple,
        0x5143 | 0x4D4F => GpuVendor::Qualcomm,
        _ => GpuVendor::Other,
    }
}

/// Filter software/WARP adapters, classify discrete vs integrated, and assign
/// sequential `device_index` values preserving the OS high-performance order.
pub(crate) fn normalize_dxgi_adapters(raw: Vec<RawGpuAdapter>) -> Vec<GpuInfo> {
    const MICROSOFT_VENDOR_ID: u32 = 0x1414;
    const WARP_DEVICE_ID: u32 = 0x008C;
    const ONE_GIB: u64 = 1024 * 1024 * 1024;

    let mut out = Vec::new();
    for adapter in raw {
        if adapter.is_software
            || (adapter.vendor_id == MICROSOFT_VENDOR_ID && adapter.device_id == WARP_DEVICE_ID)
        {
            continue;
        }
        let vendor = vendor_from_pci_id(adapter.vendor_id);
        let is_discrete = vendor == GpuVendor::Nvidia || adapter.dedicated_video_memory >= ONE_GIB;
        let trimmed = adapter
            .description
            .trim_matches(|c: char| c.is_whitespace() || c == '\0');
        let device_name = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        let Ok(device_index) = u8::try_from(out.len()) else {
            break;
        };
        out.push(GpuInfo {
            vendor,
            is_discrete,
            device_index,
            device_name,
            driver_version: adapter.driver_version,
        });
    }
    out
}

/// One Linux `/sys/class/drm/card*` device descriptor before normalization.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LinuxDrmDevice {
    pub(crate) vendor_hex: String,
    pub(crate) device_hex: Option<String>,
    pub(crate) boot_vga: Option<bool>,
}

/// Parse Linux DRM sysfs vendor/device descriptors into ordered [`GpuInfo`]
/// entries (discrete adapters ordered before integrated adapters).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn parse_linux_drm_devices(devices: &[LinuxDrmDevice]) -> Vec<GpuInfo> {
    let mut parsed: Vec<(GpuVendor, bool, Option<String>)> = Vec::new();
    for dev in devices {
        let cleaned = dev
            .vendor_hex
            .trim()
            .trim_start_matches("0x")
            .trim_start_matches("0X");
        let Ok(vendor_id) = u32::from_str_radix(cleaned, 16) else {
            continue;
        };
        let vendor = vendor_from_pci_id(vendor_id);
        // NVIDIA PCI GPUs are discrete; otherwise non-boot-VGA or multi-GPU
        // secondary AMD/Intel cards are typically discrete, while Intel/AMD
        // boot VGA is treated as integrated unless paired with no other hint.
        let is_discrete = match vendor {
            GpuVendor::Nvidia => true,
            GpuVendor::Apple => false,
            _ => dev.boot_vga == Some(false),
        };
        let device_name = dev
            .device_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|id| format!("{vendor:?} GPU ({id})"));
        parsed.push((vendor, is_discrete, device_name));
    }
    // Order discrete GPUs first to match Vulkan high-performance preference.
    parsed.sort_by_key(|(_, is_discrete, _)| !*is_discrete);
    parsed
        .into_iter()
        .enumerate()
        .filter_map(|(idx, (vendor, is_discrete, device_name))| {
            let device_index = u8::try_from(idx).ok()?;
            Some(GpuInfo {
                vendor,
                is_discrete,
                device_index,
                device_name,
                driver_version: None,
            })
        })
        .collect()
}

/// Platform GPU enumeration entry point called inside `ProbeBudget`.
pub(crate) fn enumerate_platform_gpus() -> Option<Vec<GpuInfo>> {
    #[cfg(target_os = "windows")]
    {
        enumerate_dxgi_gpus()
    }
    #[cfg(target_os = "linux")]
    {
        enumerate_linux_drm_gpus()
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some(vec![GpuInfo {
            vendor: GpuVendor::Apple,
            is_discrete: false,
            device_index: 0,
            device_name: Some("Apple Silicon GPU".to_string()),
            driver_version: None,
        }])
    }
    #[cfg(not(any(
        target_os = "windows",
        target_os = "linux",
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    {
        None
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)] // Audited Windows DXGI read-only adapter enumeration (SPEC-0012-R61).
fn enumerate_dxgi_gpus() -> Option<Vec<GpuInfo>> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE,
        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
    };
    use windows::core::Interface;

    // SAFETY: `CreateDXGIFactory1` is a standard read-only DXGI enumeration API
    // that returns a valid COM interface pointer or an HRESULT error.
    let factory1: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut raw = Vec::new();

    if let Ok(factory6) = factory1.cast::<IDXGIFactory6>() {
        let mut index: u32 = 0;
        loop {
            // SAFETY: `EnumAdapterByGpuPreference` returns an `IDXGIAdapter1`
            // or `DXGI_ERROR_NOT_FOUND` when enumeration ends.
            let adapter: IDXGIAdapter1 = match unsafe {
                factory6.EnumAdapterByGpuPreference(index, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            } {
                Ok(adapter) => adapter,
                Err(_) => break,
            };
            if let Some(entry) = read_dxgi_desc(&adapter) {
                raw.push(entry);
            }
            index = index.saturating_add(1);
            if index >= 32 {
                break;
            }
        }
    } else {
        let mut index: u32 = 0;
        loop {
            // SAFETY: `EnumAdapters1` returns an `IDXGIAdapter1` or
            // `DXGI_ERROR_NOT_FOUND` when enumeration ends.
            let adapter = match unsafe { factory1.EnumAdapters1(index) } {
                Ok(adapter) => adapter,
                Err(_) => break,
            };
            if let Some(entry) = read_dxgi_desc(&adapter) {
                raw.push(entry);
            }
            index = index.saturating_add(1);
            if index >= 32 {
                break;
            }
        }
    }

    return Some(normalize_dxgi_adapters(raw));

    fn read_dxgi_desc(adapter: &IDXGIAdapter1) -> Option<RawGpuAdapter> {
        // SAFETY: `GetDesc1` populates a stack-allocated `DXGI_ADAPTER_DESC1`.
        let desc: DXGI_ADAPTER_DESC1 = unsafe { adapter.GetDesc1() }.ok()?;
        let nul_pos = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        let description = String::from_utf16_lossy(&desc.Description[..nul_pos]);
        let is_software = (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0;
        Some(RawGpuAdapter {
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            dedicated_video_memory: desc.DedicatedVideoMemory as u64,
            is_software,
            description,
            driver_version: None,
        })
    }
}

#[cfg(target_os = "linux")]
fn enumerate_linux_drm_gpus() -> Option<Vec<GpuInfo>> {
    let entries = std::fs::read_dir("/sys/class/drm").ok()?;
    let mut devices = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("card") || name_str.contains('-') {
            continue;
        }
        let dev_dir = entry.path().join("device");
        let Ok(vendor_hex) = std::fs::read_to_string(dev_dir.join("vendor")) else {
            continue;
        };
        let device_hex = std::fs::read_to_string(dev_dir.join("device")).ok();
        let boot_vga = std::fs::read_to_string(dev_dir.join("boot_vga"))
            .ok()
            .and_then(|s| match s.trim() {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            });
        devices.push(LinuxDrmDevice {
            vendor_hex,
            device_hex,
            boot_vga,
        });
    }
    Some(parse_linux_drm_devices(&devices))
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0012-R61
    #[test]
    fn dxgi_adapter_filter_skips_software_and_orders_high_performance() {
        let raw = vec![
            RawGpuAdapter {
                vendor_id: 0x10DE,
                device_id: 0x2204,
                dedicated_video_memory: 24 * 1024 * 1024 * 1024,
                is_software: false,
                description: "NVIDIA GeForce RTX 3090\0\0".to_string(),
                driver_version: None,
            },
            RawGpuAdapter {
                vendor_id: 0x8086,
                device_id: 0x4680,
                dedicated_video_memory: 128 * 1024 * 1024,
                is_software: false,
                description: "Intel(R) UHD Graphics 770".to_string(),
                driver_version: None,
            },
            RawGpuAdapter {
                vendor_id: 0x1414,
                device_id: 0x008C,
                dedicated_video_memory: 0,
                is_software: true,
                description: "Microsoft Basic Render Driver".to_string(),
                driver_version: None,
            },
        ];
        let gpus = normalize_dxgi_adapters(raw);
        assert_eq!(gpus.len(), 2, "WARP software adapter must be excluded");
        assert_eq!(gpus[0].vendor, GpuVendor::Nvidia);
        assert!(gpus[0].is_discrete);
        assert_eq!(gpus[0].device_index, 0);
        assert_eq!(
            gpus[0].device_name.as_deref(),
            Some("NVIDIA GeForce RTX 3090")
        );

        assert_eq!(gpus[1].vendor, GpuVendor::Intel);
        assert!(!gpus[1].is_discrete);
        assert_eq!(gpus[1].device_index, 1);
        assert_eq!(
            gpus[1].device_name.as_deref(),
            Some("Intel(R) UHD Graphics 770")
        );
    }

    // SPEC-0012-R61
    #[test]
    fn linux_drm_parser_classifies_discrete_and_integrated_gpus() {
        let devices = vec![
            LinuxDrmDevice {
                vendor_hex: "0x8086\n".to_string(),
                device_hex: Some("0x4680\n".to_string()),
                boot_vga: Some(true),
            },
            LinuxDrmDevice {
                vendor_hex: "0x10de\n".to_string(),
                device_hex: Some("0x2204\n".to_string()),
                boot_vga: Some(false),
            },
        ];
        let gpus = parse_linux_drm_devices(&devices);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].vendor, GpuVendor::Nvidia);
        assert!(gpus[0].is_discrete);
        assert_eq!(gpus[0].device_index, 0);
        assert_eq!(gpus[1].vendor, GpuVendor::Intel);
        assert!(!gpus[1].is_discrete);
        assert_eq!(gpus[1].device_index, 1);
    }
}
