//! Process and host facts for `perf` (SPEC-0003 R27, R28).
//!
//! Windows facts come from three Win32 calls in this one audited module
//! (SPEC-0001 section 5.3); Linux facts come from `/proc`. Any other platform,
//! or any failed call, yields `None`; nothing is ever estimated.

/// Current process resident set size (Windows working set), in bytes.
#[must_use]
pub fn current_rss_bytes() -> Option<u64> {
    imp::current_rss_bytes()
}

/// Installed physical memory, in bytes.
#[must_use]
pub fn total_memory_bytes() -> Option<u64> {
    imp::total_memory_bytes()
}

/// Logical CPUs this process may run on, sorted ascending.
#[must_use]
pub fn process_affinity() -> Option<Vec<u32>> {
    imp::process_affinity()
}

/// Processor time this process used so far, in milliseconds.
#[must_use]
pub fn process_cpu_ms() -> Option<u64> {
    imp::process_cpu_ms()
}

/// Busy time of each logical processor since the start of the system, in
/// seconds, by processor number. Windows gives the processors of the group of
/// the caller.
#[must_use]
pub fn processor_busy_seconds() -> Option<Vec<f64>> {
    imp::processor_busy_seconds()
}

#[cfg(windows)]
mod imp {
    use windows_sys::Wdk::System::SystemInformation::{
        NtQuerySystemInformation, SystemProcessorPerformanceInformation,
    };
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessAffinityMask, GetProcessTimes,
    };
    use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;

    #[allow(unsafe_code)]
    pub(super) fn current_rss_bytes() -> Option<u64> {
        let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?;
        // SAFETY: `PROCESS_MEMORY_COUNTERS` is a plain C struct for which all-zero
        // bytes are valid. `GetCurrentProcess` returns a pseudo-handle that needs
        // no closing and is always valid for the calling process. The pointer
        // refers to a live, writable local whose size is passed as `cb`, so the
        // call writes only within it, and it is read only after success.
        unsafe {
            let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            counters.cb = size;
            if K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, size) == 0 {
                return None;
            }
            u64::try_from(counters.WorkingSetSize).ok()
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn process_cpu_ms() -> Option<u64> {
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: `GetCurrentProcess` returns an always-valid pseudo-handle; the
        // four out-pointers refer to live, writable locals that are read only
        // after the call reports success.
        let ok = unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &raw mut created,
                &raw mut exited,
                &raw mut kernel,
                &raw mut user,
            )
        };
        let ticks =
            |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
        (ok != 0).then(|| (ticks(kernel) + ticks(user)) / 10_000)
    }

    #[allow(unsafe_code)]
    pub(super) fn processor_busy_seconds() -> Option<Vec<f64>> {
        // A processor group holds at most 64 processors.
        let mut entries = [SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); 64];
        let size = u32::try_from(std::mem::size_of_val(&entries)).ok()?;
        let mut written = 0_u32;
        // SAFETY: the buffer is a live, writable local of plain C structs and its
        // size in bytes is passed as the length, so the call writes only within
        // it; `written` is a live local and is read only after success.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessorPerformanceInformation,
                entries.as_mut_ptr().cast(),
                size,
                &raw mut written,
            )
        };
        let count = usize::try_from(written).ok()?
            / std::mem::size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>();
        if status < 0 || count == 0 {
            return None;
        }
        // The kernel time holds the idle time. Ticks of 100 ns.
        Some(
            entries
                .iter()
                .take(count)
                .map(|entry| (entry.KernelTime + entry.UserTime - entry.IdleTime) as f64 / 1e7)
                .collect(),
        )
    }

    #[allow(unsafe_code)]
    pub(super) fn total_memory_bytes() -> Option<u64> {
        let size = u32::try_from(std::mem::size_of::<MEMORYSTATUSEX>()).ok()?;
        // SAFETY: `MEMORYSTATUSEX` is a plain C struct for which all-zero bytes are
        // valid; `dwLength` is set to its size as the API requires. The pointer
        // refers to a live, writable local, and it is read only after success.
        unsafe {
            let mut status: MEMORYSTATUSEX = std::mem::zeroed();
            status.dwLength = size;
            if GlobalMemoryStatusEx(&raw mut status) == 0 {
                return None;
            }
            Some(status.ullTotalPhys)
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn process_affinity() -> Option<Vec<u32>> {
        let mut process_mask: usize = 0;
        let mut system_mask: usize = 0;
        // SAFETY: `GetCurrentProcess` returns an always-valid pseudo-handle; both
        // out-pointers refer to live, writable locals that are read only after
        // the call reports success.
        let ok = unsafe {
            GetProcessAffinityMask(
                GetCurrentProcess(),
                &raw mut process_mask,
                &raw mut system_mask,
            )
        };
        if ok == 0 || process_mask == 0 {
            return None;
        }
        Some(
            (0..usize::BITS)
                .filter(|bit| process_mask & (1usize << bit) != 0)
                .collect(),
        )
    }
}

#[cfg(target_os = "linux")]
mod imp {
    pub(super) fn current_rss_bytes() -> Option<u64> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        super::kib_field(&status, "VmRSS:")
    }

    pub(super) fn process_cpu_ms() -> Option<u64> {
        // User and system time are fields 14 and 15, in ticks of 10 ms; the
        // name in field 2 may hold spaces.
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
        let user: u64 = fields.next()?.parse().ok()?;
        let system: u64 = fields.next()?.parse().ok()?;
        Some((user + system) * 10)
    }

    pub(super) fn processor_busy_seconds() -> Option<Vec<f64>> {
        super::parse_proc_stat(&std::fs::read_to_string("/proc/stat").ok()?)
    }

    pub(super) fn total_memory_bytes() -> Option<u64> {
        let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
        super::kib_field(&meminfo, "MemTotal:")
    }

    pub(super) fn process_affinity() -> Option<Vec<u32>> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))?;
        super::parse_cpu_list(line.trim()).ok()
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    pub(super) fn process_cpu_ms() -> Option<u64> {
        None
    }

    pub(super) fn processor_busy_seconds() -> Option<Vec<f64>> {
        None
    }

    pub(super) fn current_rss_bytes() -> Option<u64> {
        None
    }

    pub(super) fn total_memory_bytes() -> Option<u64> {
        None
    }

    pub(super) fn process_affinity() -> Option<Vec<u32>> {
        None
    }
}

/// Parse a `/proc` field given in kB into bytes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn kib_field(text: &str, name: &str) -> Option<u64> {
    let value = text.lines().find_map(|line| line.strip_prefix(name))?;
    let kib: u64 = value.trim().trim_end_matches("kB").trim().parse().ok()?;
    kib.checked_mul(1024)
}

/// The busy seconds of each processor in the text of `/proc/stat`, by processor
/// number; a processor without a line (offline) has 0. The fields are in ticks
/// of 10 ms: user, nice, system, idle, iowait, irq, softirq, steal. The guest
/// fields that follow are already part of the user time.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_proc_stat(text: &str) -> Option<Vec<f64>> {
    const MAX_PROCESSORS: usize = 4096;
    let mut busy = Vec::new();
    for line in text.lines() {
        // `cpu ` without a number is the sum of all.
        let Some(rest) = line.strip_prefix("cpu") else {
            continue;
        };
        if !rest.starts_with(|first: char| first.is_ascii_digit()) {
            continue;
        }
        let mut fields = rest.split_whitespace();
        let number: usize = fields.next()?.parse().ok()?;
        let ticks: Vec<u64> = fields
            .take(8)
            .map(|field| field.parse().ok())
            .collect::<Option<_>>()?;
        if number >= MAX_PROCESSORS || ticks.len() < 4 {
            return None;
        }
        let total = ticks
            .iter()
            .try_fold(0_u64, |sum, tick| sum.checked_add(*tick))?;
        let idle = ticks[3].checked_add(ticks.get(4).copied().unwrap_or(0))?;
        if busy.len() <= number {
            busy.resize(number + 1, 0.0);
        }
        busy[number] = (total - idle) as f64 / 100.0;
    }
    (!busy.is_empty()).then_some(busy)
}

/// Parse a CPU list such as `0,2,4-7`: sorted, unique, nonempty.
pub fn parse_cpu_list(list: &str) -> Result<Vec<u32>, String> {
    let mut cpus = Vec::new();
    for part in list.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err("empty CPU entry".to_string());
        }
        if let Some((start, end)) = part.split_once('-') {
            let start: u32 = start
                .trim()
                .parse()
                .map_err(|_| format!("invalid CPU range start {start:?}"))?;
            let end: u32 = end
                .trim()
                .parse()
                .map_err(|_| format!("invalid CPU range end {end:?}"))?;
            if end < start || end - start > 4095 {
                return Err("invalid CPU range".to_string());
            }
            cpus.extend(start..=end);
        } else {
            cpus.push(
                part.parse()
                    .map_err(|_| format!("invalid CPU index {part:?}"))?,
            );
        }
    }
    let count = cpus.len();
    cpus.sort_unstable();
    cpus.dedup();
    if cpus.len() != count {
        return Err("duplicate CPU index".to_string());
    }
    Ok(cpus)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_lists_parse_ranges_and_reject_malformed_entries() {
        // SPEC-0003-R28
        assert_eq!(parse_cpu_list("0,2,4-6"), Ok(vec![0, 2, 4, 5, 6]));
        for malformed in ["", "a", "1,,2", "3-1", "1,1", "0-", "-1", "1.5"] {
            assert!(parse_cpu_list(malformed).is_err(), "{malformed}");
        }
    }

    #[test]
    fn proc_fields_parse_kib_values() {
        // SPEC-0003-R27
        let status = "Name:\tseeky\nVmRSS:\t  2048 kB\n";
        assert_eq!(kib_field(status, "VmRSS:"), Some(2_097_152));
        assert_eq!(kib_field(status, "VmHWM:"), None);
        assert_eq!(kib_field("VmRSS: lots kB", "VmRSS:"), None);
    }

    #[test]
    fn linux_processor_times_are_read() {
        let stat = "cpu  9 9 9 9 9 9 9 9 0 0\n\
                    cpu0 100 10 40 500 50 3 2 5 7 0\n\
                    cpu2 1 0 1 98 0\n\
                    intr 12345\n\
                    ctxt 6\n";
        // Idle and iowait are not busy; guest time is inside the user time.
        assert_eq!(parse_proc_stat(stat), Some(vec![1.6, 0.0, 0.02]));
        for malformed in [
            "",
            "cpu  1 2 3 4\n",
            "cpu0 1 2 x 4\n",
            "cpu0 1 2\n",
            "cpu99999999 1 2 3 4\n",
            "cpu0 18446744073709551615 1 0 0\n",
        ] {
            assert_eq!(parse_proc_stat(malformed), None, "{malformed:?}");
        }
    }

    #[test]
    fn processor_busy_seconds_grow() {
        let total = || processor_busy_seconds().map(|busy| busy.iter().sum::<f64>());
        let Some(first) = total() else {
            return;
        };
        // Asking is work too, so this ends without a sleep; the limit only
        // keeps a broken reading from running forever.
        let started = std::time::Instant::now();
        while total().is_some_and(|now| now <= first) {
            assert!(started.elapsed().as_secs() < 30, "the busy time stands");
        }
        assert!(total().is_some_and(|now| now > first));
    }

    #[test]
    fn host_facts_are_real_or_absent() {
        // SPEC-0003-R27: never a fabricated zero.
        if let Some(rss) = current_rss_bytes() {
            assert!(rss > 0);
        }
        if let Some(total) = total_memory_bytes() {
            assert!(total > 0);
        }
        if let Some(cpus) = process_affinity() {
            assert!(!cpus.is_empty());
        }
    }
}
