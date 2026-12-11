//! Runtime-owned Vulkan adapter enumeration for the adapter-aware Linux pack.
//!
//! The pack builds against the same pinned Dawn version as the WebGPU provider
//! and exports a versioned C ABI list. The engine copies only the public fields
//! and the private UUID identity; the desktop never sees the UUIDs.

use super::{AdapterBinding, WebGpuAdapterChoice};
use crate::provider::gpu_probe::vendor_from_pci_id;
use seeky_core::GpuInfo;
use sha2::{Digest, Sha256};
use std::path::Path;

const ABI_VERSION: u32 = 1;
const IDENTITY_VULKAN_UUID: u8 = 2;
const MAX_ADAPTERS: usize = 64;

// V1 is frozen: any field, order, or size change needs a new export symbol
// (`SeekyWebGpuEnumerateAdaptersV2`) and a matching ABI version. These
// assertions keep the pack's C static_asserts and this mirror in lockstep.
const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<SeekyWebGpuAdapterV1>() == 376);
    assert!(offset_of!(SeekyWebGpuAdapterV1, luid) == 16);
    assert!(offset_of!(SeekyWebGpuAdapterV1, device_uuid) == 24);
    assert!(offset_of!(SeekyWebGpuAdapterV1, driver_uuid) == 40);
    assert!(offset_of!(SeekyWebGpuAdapterV1, name) == 56);
    assert!(offset_of!(SeekyWebGpuAdapterV1, driver_version) == 312);
};

/// Mirrors `SeekyWebGpuAdapterV1` in the Linux pack patch. Fixed-size fields
/// keep the C and Rust layouts identical on x86_64.
#[repr(C)]
#[derive(Clone, Copy)]
struct SeekyWebGpuAdapterV1 {
    abi_version: u32,
    vendor_id: u32,
    device_id: u32,
    is_discrete: u8,
    is_software: u8,
    identity_kind: u8,
    reserved: u8,
    luid: u64,
    device_uuid: [u8; 16],
    driver_uuid: [u8; 16],
    name: [u8; 256],
    driver_version: [u8; 64],
}

impl Default for SeekyWebGpuAdapterV1 {
    fn default() -> Self {
        Self {
            abi_version: 0,
            vendor_id: 0,
            device_id: 0,
            is_discrete: 0,
            is_software: 0,
            identity_kind: 0,
            reserved: 0,
            luid: 0,
            device_uuid: [0; 16],
            driver_uuid: [0; 16],
            name: [0; 256],
            driver_version: [0; 64],
        }
    }
}

type EnumerateAdapters = unsafe extern "C" fn(*mut SeekyWebGpuAdapterV1, usize) -> usize;

#[allow(unsafe_code)] // Audited symbol lookup and call into the adapter-aware pack.
pub(super) fn choices(library: &Path) -> Vec<WebGpuAdapterChoice> {
    // SAFETY: the library path is the pack the engine already validated and
    // ORT registered for this process. The symbol has the pack's declared C ABI
    // and the buffers live for the duration of each call.
    let Ok(loaded) = (unsafe { libloading::Library::new(library) }) else {
        return Vec::new();
    };
    // SAFETY: the symbol name is fixed by the pack ABI; an older pack without it
    // returns an error and we keep Automatic.
    let Ok(enumerate) =
        (unsafe { loaded.get::<EnumerateAdapters>(b"SeekyWebGpuEnumerateAdaptersV1\0") })
    else {
        return Vec::new();
    };

    // SAFETY: a null output buffer with zero capacity only asks for the count.
    let count = unsafe { enumerate(std::ptr::null_mut(), 0) };
    if count == 0 {
        return Vec::new();
    }
    let capacity = count.min(MAX_ADAPTERS);
    let mut entries = vec![SeekyWebGpuAdapterV1::default(); capacity];
    // SAFETY: `entries` is writable for exactly `capacity` entries; the pack
    // never writes beyond the capacity it is given.
    let filled = unsafe { enumerate(entries.as_mut_ptr(), capacity) }.min(capacity);

    drop_ambiguous(
        entries
            .iter()
            .take(filled)
            .enumerate()
            .filter_map(|(index, entry)| choice_from_entry(entry, index))
            .collect(),
    )
}

/// A private key that names two adapters cannot identify either one. Keep the
/// picker usable and fail closed: a saved duplicate token resolves to
/// [`WebGpuSelection::Unavailable`] and the CPU path.
fn drop_ambiguous(choices: Vec<WebGpuAdapterChoice>) -> Vec<WebGpuAdapterChoice> {
    use std::collections::HashMap;
    let mut counts: HashMap<String, usize> = HashMap::new();
    for choice in &choices {
        *counts.entry(choice.private_key().to_owned()).or_default() += 1;
    }
    choices
        .into_iter()
        .filter(|choice| counts.get(choice.private_key()) == Some(&1))
        .collect()
}

fn choice_from_entry(entry: &SeekyWebGpuAdapterV1, index: usize) -> Option<WebGpuAdapterChoice> {
    if entry.abi_version != ABI_VERSION
        || entry.identity_kind != IDENTITY_VULKAN_UUID
        || entry.is_software != 0
        || entry.device_uuid.iter().all(|byte| *byte == 0)
        || entry.driver_uuid.iter().all(|byte| *byte == 0)
    {
        return None;
    }
    let name = c_text(&entry.name);
    if name.is_empty() {
        return None;
    }
    let driver_version = c_text(&entry.driver_version);
    let device_index = u8::try_from(index).ok()?;
    let key = format!(
        "{:x}",
        Sha256::digest(format!("vulkan-uuid:{}", hex(&entry.device_uuid)))
    );
    Some(WebGpuAdapterChoice {
        binding: AdapterBinding::VulkanUuid {
            device: entry.device_uuid,
            driver: entry.driver_uuid,
        },
        key,
        gpu: GpuInfo {
            vendor: vendor_from_pci_id(entry.vendor_id),
            is_discrete: entry.is_discrete != 0,
            device_index,
            device_name: Some(name),
            driver_version: (!driver_version.is_empty()).then_some(driver_version),
        },
    })
}

fn c_text(buffer: &[u8]) -> String {
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end]).trim().to_string()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(device: [u8; 16], driver: [u8; 16]) -> SeekyWebGpuAdapterV1 {
        let mut entry = SeekyWebGpuAdapterV1 {
            abi_version: ABI_VERSION,
            vendor_id: 0x10de,
            device_id: 0x2204,
            is_discrete: 1,
            identity_kind: IDENTITY_VULKAN_UUID,
            device_uuid: device,
            driver_uuid: driver,
            ..SeekyWebGpuAdapterV1::default()
        };
        entry.name[..16].copy_from_slice(b"NVIDIA fixture\0\0");
        entry.driver_version[..10].copy_from_slice(b"vulkan-42\0");
        entry
    }

    // SPEC-0012-R44
    #[test]
    fn linux_adapter_choices_use_the_runtime_export_identity() {
        let choice = choice_from_entry(&entry([3; 16], [4; 16]), 0).expect("selectable adapter");
        assert_eq!(choice.gpu().device_name.as_deref(), Some("NVIDIA fixture"));
        assert_eq!(choice.gpu().device_index, 0);
        assert!(choice.gpu().is_discrete);
        assert_eq!(choice.gpu().driver_version.as_deref(), Some("vulkan-42"));
        assert_eq!(
            choice.binding(),
            AdapterBinding::VulkanUuid {
                device: [3; 16],
                driver: [4; 16],
            }
        );
        assert!(!choice.private_key().is_empty());
    }

    // SPEC-0012-R44
    #[test]
    fn linux_adapter_key_ignores_driver_uuid_changes() {
        let old = choice_from_entry(&entry([3; 16], [4; 16]), 0).expect("old driver");
        let new = choice_from_entry(&entry([3; 16], [9; 16]), 0).expect("new driver");
        assert_eq!(old.private_key(), new.private_key());
        assert_ne!(old.binding(), new.binding());
    }

    // SPEC-0012-R44
    #[test]
    fn linux_zero_uuid_adapter_is_not_selectable() {
        assert!(choice_from_entry(&entry([0; 16], [4; 16]), 0).is_none());
    }

    // SPEC-0012-R44
    #[test]
    fn linux_zero_driver_uuid_adapter_is_not_selectable() {
        assert!(choice_from_entry(&entry([3; 16], [0; 16]), 0).is_none());
    }

    // SPEC-0012-R44
    #[test]
    fn linux_duplicate_device_uuid_is_not_selectable() {
        let one = choice_from_entry(&entry([3; 16], [4; 16]), 0).expect("first adapter");
        let duplicate = choice_from_entry(&entry([3; 16], [5; 16]), 1).expect("second adapter");
        assert_eq!(one.private_key(), duplicate.private_key());
        let choices = drop_ambiguous(vec![one, duplicate]);
        assert!(
            choices.is_empty(),
            "a duplicate key must never be offered as a selectable adapter"
        );
    }

    // SPEC-0012-R44
    #[test]
    fn linux_software_adapter_is_not_selectable() {
        let mut software = entry([3; 16], [4; 16]);
        software.is_software = 1;
        assert!(choice_from_entry(&software, 0).is_none());
    }
}
