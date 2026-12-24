// Audited native Windows device identity queries. The engine never forwards raw identifiers.

use ort::device::Device;

const ADAPTER_SELECTION_CAPABILITY: &std::ffi::CStr = c"SeekyD3D12AdapterLuid";

use super::{AdapterBinding, WebGpuAdapterChoice};
use crate::provider::device_memory::CardMemory;
use crate::provider::gpu_probe::{RawGpuAdapter, normalize_dxgi_adapters};
use seeky_core::GpuInfo;
use sha2::{Digest, Sha256};
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_PHYSICAL_ADAPTER_COUNT,
    D3DKMT_PNP_KEY_HARDWARE, D3DKMT_QUERY_PHYSICAL_ADAPTER_PNP_KEY, D3DKMT_QUERYADAPTERINFO,
    D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER, D3DKMT_QUERYSTATISTICS_QUERY_SEGMENT,
    D3DKMT_QUERYSTATISTICS_SEGMENT, D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid,
    D3DKMTQueryAdapterInfo, D3DKMTQueryStatistics, KMTQAITYPE_PHYSICALADAPTERCOUNT,
    KMTQAITYPE_PHYSICALADAPTERPNPKEY, KMTQUERYADAPTERINFOTYPE,
};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{DEVPKEY_Device_DriverVersion, DEVPROP_TYPE_STRING};
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE,
    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
    DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter1, IDXGIAdapter3, IDXGIFactory6,
};
use windows::core::{Interface, PCWSTR, PWSTR};

/// The adapters of the machine, the fastest first.
fn adapters() -> Option<Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)>> {
    // SAFETY: DXGI initializes the returned COM interface on success.
    let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut adapters = Vec::new();
    for index in 0..32 {
        // SAFETY: DXGI initializes the adapter/descriptor on success.
        let Ok(adapter): windows::core::Result<IDXGIAdapter1> = (unsafe {
            factory.EnumAdapterByGpuPreference(index, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
        }) else {
            break;
        };
        if let Ok(desc) = unsafe { adapter.GetDesc1() } {
            adapters.push((adapter, desc));
        }
    }
    Some(adapters)
}

/// The adapter as R61 reports it; `None` for software and unknown ones.
fn gpu_info(desc: &DXGI_ADAPTER_DESC1) -> Option<GpuInfo> {
    let name_end = desc
        .Description
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(desc.Description.len());
    let raw = RawGpuAdapter {
        vendor_id: desc.VendorId,
        device_id: desc.DeviceId,
        is_software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
        description: String::from_utf16_lossy(&desc.Description[..name_end]),
        dedicated_video_memory: desc.DedicatedVideoMemory as u64,
        driver_version: None,
    };
    normalize_dxgi_adapters(vec![raw]).pop()
}

fn luid_value(luid: LUID) -> u64 {
    (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart)
}

/// The memory of the chosen card, or of the only discrete one (SPEC-0012-R68).
/// `None` when there is no such card or a number cannot be read.
pub(crate) fn card_memory(chosen: Option<u64>) -> Option<CardMemory> {
    let mut cards = adapters()?.into_iter().filter_map(|(adapter, desc)| {
        let gpu = gpu_info(&desc)?;
        let wanted = match chosen {
            Some(luid) => luid_value(desc.AdapterLuid) == luid,
            None => gpu.is_discrete,
        };
        wanted.then_some((adapter, desc, gpu.vendor))
    });
    let (adapter, desc, vendor) = cards.next()?;
    if cards.next().is_some() {
        return None;
    }
    Some(CardMemory {
        vendor,
        dedicated: desc.DedicatedVideoMemory as u64,
        used: resident_bytes(desc.AdapterLuid)?,
        own: own_bytes(&adapter)?,
    })
}

/// What this process uses of the adapter's own memory.
fn own_bytes(adapter: &IDXGIAdapter1) -> Option<u64> {
    let adapter: IDXGIAdapter3 = adapter.cast().ok()?;
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: the interface is live and DXGI writes the whole structure.
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
    Some(info.CurrentUsage)
}

/// What all processes use of the adapter's own memory, from the statistics that
/// Task Manager shows.
fn resident_bytes(luid: LUID) -> Option<u64> {
    let query = |kind, segment| {
        let mut statistics = D3DKMT_QUERYSTATISTICS {
            Type: kind,
            AdapterLuid: luid,
            ..Default::default()
        };
        statistics.Anonymous.QuerySegment =
            D3DKMT_QUERYSTATISTICS_QUERY_SEGMENT { SegmentId: segment };
        // SAFETY: the input is initialized for its kind. The binding asks for a
        // const pointer, but the kernel writes the result into the same live
        // structure, so the pointer comes from a mutable reference.
        unsafe { D3DKMTQueryStatistics(std::ptr::from_mut(&mut statistics).cast_const()) }
            .is_ok()
            .then_some(statistics.QueryResult)
    };
    let adapter = query(D3DKMT_QUERYSTATISTICS_ADAPTER, 0)?;
    // SAFETY: the kind of the query selects this field of the result.
    let segments = unsafe { adapter.AdapterInformation.NbSegments };
    let mut resident = 0_u64;
    for segment in 0..segments {
        let result = query(D3DKMT_QUERYSTATISTICS_SEGMENT, segment)?;
        // SAFETY: as above.
        let segment = unsafe { result.SegmentInformation };
        // An aperture segment is a window to system memory.
        if segment.Aperture == 0 {
            resident = resident.saturating_add(segment.BytesResident);
        }
    }
    Some(resident)
}

#[cfg(all(test, feature = "hw-tests"))]
#[test]
fn the_memory_of_a_real_card_is_plausible() {
    if let Some(card) = card_memory(None) {
        assert!(card.used > 0 && card.used <= card.dedicated, "{card:?}");
        assert!(card.own <= card.used, "{card:?}");
    }
}

pub(super) fn choices() -> Option<Vec<WebGpuAdapterChoice>> {
    let mut choices = Vec::new();
    let mut inventory_index = 0;
    for (_, desc) in adapters()? {
        let Some(mut gpu) = gpu_info(&desc) else {
            continue;
        };
        gpu.device_index = inventory_index;
        inventory_index += 1;
        if gpu.device_name.is_none() {
            continue;
        }
        if let Some((key, driver_version)) =
            AdapterHandle::open(desc.AdapterLuid).and_then(|handle| handle.hardware_key())
        {
            gpu.driver_version = driver_version;
            choices.push(WebGpuAdapterChoice {
                binding: AdapterBinding::WindowsLuid(luid_value(desc.AdapterLuid)),
                key,
                gpu,
            });
        }
    }
    let mut duplicates = std::collections::HashSet::new();
    let mut observed = std::collections::HashSet::new();
    for adapter in &choices {
        if !observed.insert(adapter.key.as_str()) {
            duplicates.insert(adapter.key.clone());
        }
    }
    choices.retain(|adapter| !duplicates.contains(adapter.key.as_str()));
    Some(choices)
}

struct AdapterHandle(u32);

impl AdapterHandle {
    fn open(luid: LUID) -> Option<Self> {
        let mut input = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: luid,
            hAdapter: 0,
        };
        // SAFETY: both fields are initialized. The kernel owns the returned
        // handle until Drop closes it.
        unsafe { D3DKMTOpenAdapterFromLuid(&mut input) }
            .is_ok()
            .then(|| Self(input.hAdapter))
    }

    fn query<T>(&self, kind: KMTQUERYADAPTERINFOTYPE, data: &mut T) -> Option<()> {
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.0,
            Type: kind,
            pPrivateDriverData: std::ptr::from_mut(data).cast(),
            PrivateDriverDataSize: u32::try_from(size_of::<T>()).ok()?,
        };
        // SAFETY: each caller provides the structure required by its query
        // kind. All writable memory is live during this synchronous call.
        unsafe { D3DKMTQueryAdapterInfo(&mut query) }
            .is_ok()
            .then_some(())
    }

    fn hardware_key(&self) -> Option<(String, Option<String>)> {
        let mut count = D3DKMT_PHYSICAL_ADAPTER_COUNT { Count: 0 };
        self.query(KMTQAITYPE_PHYSICALADAPTERCOUNT, &mut count)?;
        if count.Count != 1 {
            return None;
        }
        let mut buffer = [0_u16; 1024];
        let mut length = u32::try_from(buffer.len()).ok()?;
        let mut key = D3DKMT_QUERY_PHYSICAL_ADAPTER_PNP_KEY {
            PhysicalAdapterIndex: 0,
            PnPKeyType: D3DKMT_PNP_KEY_HARDWARE,
            pDest: PWSTR(buffer.as_mut_ptr()),
            pCchDest: &mut length,
        };
        self.query(KMTQAITYPE_PHYSICALADAPTERPNPKEY, &mut key)?;
        let end = buffer.iter().position(|unit| *unit == 0)?;
        if end == 0 {
            return None;
        }
        let normalized = String::from_utf16(&buffer[..end])
            .ok()?
            .to_ascii_uppercase();
        let instance = pnp_device_instance(&normalized)?;
        let hash = format!("{:x}", Sha256::digest(instance.as_bytes()));
        Some((hash, driver_version(&instance)))
    }
}

fn pnp_device_instance(normalized: &str) -> Option<String> {
    let hardware_path = normalized
        .split_once(r"\ENUM\")
        .map_or(normalized, |(_, id)| id);
    // The hardware registry key can name a subkey beneath the device
    // instance. Configuration Manager uses the first three components.
    let mut parts = hardware_path.split('\\');
    let bus = parts.next()?;
    let device = parts.next()?;
    let location = parts.next()?;
    if bus.is_empty() || device.is_empty() || location.is_empty() {
        return None;
    }
    Some(format!("{bus}\\{device}\\{location}"))
}

#[test]
fn registry_subkey_does_not_change_the_pnp_device_instance() {
    let instance = r"PCI\VEN_FFFF&DEV_0001\EXAMPLE";
    let path =
        format!(r"\REGISTRY\MACHINE\SYSTEM\CURRENTCONTROLSET\ENUM\{instance}\DEVICE PARAMETERS");
    assert_eq!(pnp_device_instance(&path).as_deref(), Some(instance));
    assert_eq!(pnp_device_instance(instance).as_deref(), Some(instance));
    assert_eq!(pnp_device_instance(r"PCI\VEN_FFFF&DEV_0001"), None);
}

fn driver_version(instance: &str) -> Option<String> {
    let id: Vec<u16> = instance.encode_utf16().chain([0]).collect();
    let mut devnode = 0;
    // SAFETY: the identifier is null-terminated and the Configuration
    // Manager writes the instance handle into devnode.
    let status =
        unsafe { CM_Locate_DevNodeW(&mut devnode, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) };
    if status != CR_SUCCESS {
        return None;
    }
    let mut kind = DEVPROP_TYPE_STRING;
    let mut version = [0_u16; 64];
    let mut size = u32::try_from(size_of_val(&version)).ok()?;
    // SAFETY: version is a writable aligned UTF-16 buffer of size bytes;
    // the property and handle came from the present physical device.
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            devnode,
            &DEVPKEY_Device_DriverVersion,
            &mut kind,
            Some(version.as_mut_ptr().cast()),
            &mut size,
            0,
        )
    };
    if status != CR_SUCCESS || kind != DEVPROP_TYPE_STRING {
        return None;
    }
    let end = version.iter().position(|unit| *unit == 0)?;
    let value = String::from_utf16(&version[..end]).ok()?;
    (!value.is_empty() && value.bytes().all(|b| b.is_ascii_digit() || b == b'.')).then_some(value)
}

impl Drop for AdapterHandle {
    fn drop(&mut self) {
        // SAFETY: this handle was obtained from D3DKMTOpenAdapterFromLuid
        // and is closed exactly once.
        let _ = unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: self.0 }) };
    }
}

pub(crate) fn selectable_adapter_luid(device: &Device<'_>) -> Option<u64> {
    use ort::AsPointer;
    use std::ffi::CStr;

    if !crate::webgpu::is_webgpu_gpu(device) {
        return None;
    }
    let api = ort::api();
    // SAFETY: the environment owns the device and both metadata maps for the
    // lifetime of this function. ORT returns null for unavailable metadata.
    unsafe {
        let capabilities = (api.EpDevice_EpMetadata)(device.ptr());
        if capabilities.is_null() {
            return None;
        }
        let capability = (api.GetKeyValue)(capabilities, ADAPTER_SELECTION_CAPABILITY.as_ptr());
        if capability.is_null() || CStr::from_ptr(capability) != c"2" {
            return None;
        }
        let hardware = (api.HardwareDevice_Metadata)(device.hardware_device().ptr());
        if hardware.is_null() {
            return None;
        }
        let value = (api.GetKeyValue)(hardware, c"LUID".as_ptr());
        if value.is_null() {
            return None;
        }
        CStr::from_ptr(value).to_str().ok()?.parse().ok()
    }
}
