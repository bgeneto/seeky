//! OS version, installed and available memory, and free disk space for the
//! startup record (SPEC-0017-R7, §4.3; WP-8.6).
//!
//! Each read is a public number or version string: no host, account, serial,
//! or path leaves this module. A read the platform cannot answer is `None`,
//! and the record shows `unknown`.

use std::path::Path;

const MIB: u64 = 1024 * 1024;

/// Installed and available physical memory, in MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Memory {
    pub total_mb: u64,
    pub available_mb: u64,
}

/// The OS version: `major.minor.build.revision` on Windows, the
/// `/etc/os-release` `VERSION_ID` on Linux; `None` elsewhere.
pub(crate) fn os_version() -> Option<String> {
    #[cfg(windows)]
    {
        let version = windows_version::OsVersion::current();
        Some(format!(
            "{}.{}.{}.{}",
            version.major,
            version.minor,
            version.build,
            windows_version::revision()
        ))
    }
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/etc/os-release").ok()?;
        os_release_version(&text)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// `ID` and `VERSION_ID` of an os-release file, as `id-version`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn os_release_version(text: &str) -> Option<String> {
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .map(|value| value.trim().trim_matches('"').to_string())
            .filter(|value| !value.is_empty())
    };
    match (field("ID"), field("VERSION_ID")) {
        (Some(id), Some(version)) => Some(format!("{id}-{version}")),
        (Some(id), None) => Some(id),
        (None, Some(version)) => Some(version),
        (None, None) => None,
    }
}

/// Physical memory, from `GlobalMemoryStatusEx` on Windows and
/// `/proc/meminfo` on Linux; `None` elsewhere or when the read fails.
pub(crate) fn memory() -> Option<Memory> {
    #[cfg(windows)]
    {
        windows_memory::read().map(|(total, available)| Memory {
            total_mb: total / MIB,
            available_mb: available / MIB,
        })
    }
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        meminfo(&text)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// `MemTotal` and `MemAvailable` of a `/proc/meminfo` text (kB values).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn meminfo(text: &str) -> Option<Memory> {
    let kilobytes = |name: &str| -> Option<u64> {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    Some(Memory {
        total_mb: kilobytes("MemTotal")? * 1024 / MIB,
        available_mb: kilobytes("MemAvailable")? * 1024 / MIB,
    })
}

/// Free space on the volume holding `dir`, in MiB.
pub(crate) fn free_disk_mb(dir: &Path) -> Option<u64> {
    fs4::available_space(dir).ok().map(|bytes| bytes / MIB)
}

#[cfg(windows)]
mod windows_memory {
    /// `MEMORYSTATUSEX` from sysinfoapi.h: the documented field order and
    /// widths; `dwLength` must hold the structure's size before the call.
    #[repr(C)]
    #[derive(Default)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    // SAFETY: the declaration matches `BOOL GlobalMemoryStatusEx(
    // LPMEMORYSTATUSEX lpBuffer)` in sysinfoapi.h (kernel32): one pointer
    // argument, a 32-bit `BOOL` result, the `system` calling convention.
    // Audited in SPEC-0001 §5.3.
    #[allow(unsafe_code)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    }

    /// `(ullTotalPhys, ullAvailPhys)` in bytes, or `None` when the call fails.
    #[allow(unsafe_code)]
    pub(super) fn read() -> Option<(u64, u64)> {
        let mut status = MemoryStatusEx {
            length: u32::try_from(std::mem::size_of::<MemoryStatusEx>()).ok()?,
            ..MemoryStatusEx::default()
        };
        // SAFETY: `GlobalMemoryStatusEx` writes only into the caller-owned
        // `MEMORYSTATUSEX` it is given; `status` is a live, zero-initialised
        // local with the documented `#[repr(C)]` layout and its size in
        // `dwLength`, the pointer is valid and exclusive for the call, and
        // nothing retains it afterwards. The function takes no handle and has
        // no other effect. Audited in SPEC-0001 §5.3.
        let ok = unsafe { GlobalMemoryStatusEx(&raw mut status) };
        (ok != 0).then_some((status.total_phys, status.avail_phys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0017-R7: the os-release version is the distribution id and
    // version, never a host or a name the user set.
    #[test]
    fn os_release_gives_id_and_version() {
        let text =
            "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\nPRETTY_NAME=\"Ubuntu 24.04 LTS\"\n";
        assert_eq!(os_release_version(text).as_deref(), Some("ubuntu-24.04"));
        assert_eq!(os_release_version("ID=arch\n").as_deref(), Some("arch"));
        assert_eq!(os_release_version("NAME=x\n"), None);
    }

    // SPEC-0017-R7: `/proc/meminfo` kB values become MiB; a missing line is
    // no reading, not zero.
    #[test]
    fn meminfo_reads_total_and_available() {
        let text = "MemTotal:       16384000 kB\nMemFree:  100 kB\nMemAvailable:    8192000 kB\n";
        assert_eq!(
            meminfo(text),
            Some(Memory {
                total_mb: 16_000,
                available_mb: 8_000
            })
        );
        assert_eq!(meminfo("MemTotal: 1024 kB\n"), None);
    }

    // SPEC-0017-R7: the live reads answer on the platforms that have them,
    // with available memory at most the total.
    #[test]
    fn live_reads_answer_on_supported_platforms() {
        if cfg!(any(windows, target_os = "linux")) {
            let memory = memory().expect("a memory reading");
            assert!(memory.total_mb > 0);
            assert!(memory.available_mb <= memory.total_mb);
            assert!(os_version().is_some_and(|version| !version.is_empty()));
        }
        assert!(free_disk_mb(&std::env::temp_dir()).is_some());
    }
}
