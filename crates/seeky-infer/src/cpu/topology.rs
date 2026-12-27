//! Reads the cores and their efficiency classes from the system.

use seeky_core::{CpuTopology, LogicalCpu};
use std::sync::OnceLock;

/// `CpuSetInformation`, the only type of entry that describes a processor.
const CPU_SET_TYPE: u32 = 0;

/// The processor of this computer, read once.
#[must_use]
pub fn cpu_topology() -> &'static CpuTopology {
    static TOPOLOGY: OnceLock<CpuTopology> = OnceLock::new();
    TOPOLOGY.get_or_init(read_topology)
}

fn read_topology() -> CpuTopology {
    let cpus = cpu_set_bytes().map_or_else(Vec::new, |bytes| parse_cpu_sets(&bytes));
    if cpus.is_empty() {
        CpuTopology::unknown(std::thread::available_parallelism().map_or(1, std::num::NonZero::get))
    } else {
        CpuTopology::new(cpus)
    }
}

/// The processors in the answer of `GetSystemCpuSetInformation`: entries of
/// little-endian fields, each as long as its first field says. An entry that is
/// empty, too short for its fields, or longer than what is left ends the list.
fn parse_cpu_sets(bytes: &[u8]) -> Vec<LogicalCpu> {
    let mut cpus = Vec::new();
    let mut rest = bytes;
    while let Some(&[s0, s1, s2, s3]) = rest.get(..4) {
        let Ok(size) = usize::try_from(u32::from_le_bytes([s0, s1, s2, s3])) else {
            break;
        };
        // Size and type: less cannot be an entry.
        if size < 8 {
            break;
        }
        let Some((entry, tail)) = rest.split_at_checked(size) else {
            break;
        };
        rest = tail;
        if entry[4..8] != CPU_SET_TYPE.to_le_bytes() {
            continue;
        }
        // Id, group, number, core, last level cache, NUMA node, class.
        let Some(&[i0, i1, i2, i3, g0, g1, number, core, _, _, class]) = entry.get(8..19) else {
            break;
        };
        let group = u16::from_le_bytes([g0, g1]);
        cpus.push(LogicalCpu {
            id: u32::from_le_bytes([i0, i1, i2, i3]),
            group,
            number,
            // The core index starts again in every group.
            core: u32::from(group) << 8 | u32::from(core),
            class,
        });
    }
    cpus
}

/// The CPU sets as Windows writes them, `None` when it does not answer.
#[cfg(windows)]
#[allow(unsafe_code)] // Audited read of the CPU sets of Windows (SPEC-0001-R6).
fn cpu_set_bytes() -> Option<Vec<u8>> {
    use windows::Win32::System::SystemInformation::GetSystemCpuSetInformation;

    let mut needed = 0_u32;
    // SAFETY: without a buffer and with length 0 the call writes only `needed`,
    // a live local. The result is the expected "buffer too small".
    let _ = unsafe { GetSystemCpuSetInformation(None, 0, &raw mut needed, None, None) };
    // The second round is for a size that grew between the two calls.
    for _ in 0..2 {
        if needed == 0 {
            break;
        }
        // Words of 8 bytes, so the buffer is aligned for the entries.
        let mut buffer = vec![0_u64; usize::try_from(needed).ok()?.div_ceil(8)];
        let capacity = u32::try_from(size_of_val(buffer.as_slice())).ok()?;
        let mut written = 0_u32;
        // SAFETY: `buffer` is live, aligned, and `capacity` bytes long; the call
        // writes at most that many, writes `written`, and keeps no pointer.
        let read = unsafe {
            GetSystemCpuSetInformation(
                Some(buffer.as_mut_ptr().cast()),
                capacity,
                &raw mut written,
                None,
                None,
            )
        };
        if read.as_bool() {
            let length = usize::try_from(written).ok()?;
            return Some(
                buffer
                    .iter()
                    .flat_map(|word| word.to_ne_bytes())
                    .take(length)
                    .collect(),
            );
        }
        if written <= capacity {
            break;
        }
        needed = written;
    }
    None
}

#[cfg(not(windows))]
fn cpu_set_bytes() -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::CoreChoice;

    /// One entry of 32 bytes, as long as those of Windows.
    fn entry(kind: u32, id: u32, group: u16, number: u8, core: u8, class: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&32_u32.to_le_bytes());
        bytes.extend_from_slice(&kind.to_le_bytes());
        bytes.extend_from_slice(&id.to_le_bytes());
        bytes.extend_from_slice(&group.to_le_bytes());
        // Number, core, last level cache, NUMA node, class.
        bytes.extend_from_slice(&[number, core, 0, 0, class]);
        bytes.resize(32, 0);
        bytes
    }

    /// A hybrid processor in two groups: in each, one performance core with two
    /// logical processors and one efficient core.
    fn two_groups() -> Vec<u8> {
        [
            entry(CPU_SET_TYPE, 256, 0, 0, 0, 1),
            entry(CPU_SET_TYPE, 257, 0, 1, 0, 1),
            entry(CPU_SET_TYPE, 258, 0, 2, 2, 0),
            entry(CPU_SET_TYPE, 512, 1, 0, 0, 1),
            entry(CPU_SET_TYPE, 513, 1, 1, 0, 1),
            entry(CPU_SET_TYPE, 514, 1, 2, 2, 0),
        ]
        .concat()
    }

    fn cpu(id: u32, group: u16, number: u8, core: u32, class: u8) -> LogicalCpu {
        LogicalCpu {
            id,
            group,
            number,
            core,
            class,
        }
    }

    #[test]
    fn cpu_sets_are_read_with_their_class() {
        let cpus = parse_cpu_sets(&two_groups());
        assert_eq!(
            cpus,
            [
                cpu(256, 0, 0, 0, 1),
                cpu(257, 0, 1, 0, 1),
                cpu(258, 0, 2, 2, 0),
                cpu(512, 1, 0, 0x100, 1),
                cpu(513, 1, 1, 0x100, 1),
                cpu(514, 1, 2, 0x102, 0),
            ]
        );
        let topology = CpuTopology::new(cpus);
        assert_eq!(topology.logical_processors(), 6);
        assert_eq!(topology.physical_cores(CoreChoice::Performance), 2);
        assert_eq!(topology.physical_cores(CoreChoice::Efficient), 2);
        assert_eq!(topology.ids(CoreChoice::Efficient), [258, 514]);
        assert_eq!(topology.kind_of(1, 2), Some(CoreChoice::Efficient));
    }

    #[test]
    fn a_cut_or_empty_answer_is_no_panic() {
        let bytes = two_groups();
        let all = parse_cpu_sets(&bytes);
        for length in 0..bytes.len() {
            assert_eq!(parse_cpu_sets(&bytes[..length]), all[..length / 32]);
        }
        assert!(parse_cpu_sets(&[]).is_empty());
        for size in [0_u32, 1, 4, 7, 8, 18, u32::MAX] {
            let mut bad = entry(CPU_SET_TYPE, 1, 0, 0, 0, 0);
            bad[..4].copy_from_slice(&size.to_le_bytes());
            assert!(parse_cpu_sets(&bad).is_empty(), "size {size}");
            let after_one = [entry(CPU_SET_TYPE, 1, 0, 0, 0, 0), bad].concat();
            assert_eq!(parse_cpu_sets(&after_one).len(), 1, "size {size}");
        }
    }

    #[test]
    fn an_entry_of_another_type_is_skipped() {
        let bytes = [entry(7, 1, 0, 0, 0, 0), entry(CPU_SET_TYPE, 2, 0, 1, 1, 0)].concat();
        assert_eq!(parse_cpu_sets(&bytes), [cpu(2, 0, 1, 1, 0)]);
    }

    #[test]
    fn this_computer_has_at_least_one_processor() {
        let topology = cpu_topology();
        assert!(topology.logical_processors() >= 1);
        assert!(topology.physical_cores(CoreChoice::Any) >= 1);
        // Windows always describes its processors.
        assert_eq!(topology.is_known(), cfg!(windows));
    }
}
