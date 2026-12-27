//! Bounded, in-process hardware detection (SPEC-0012-R3, §5.2).
//!
//! Every probe field is independent: a failing or slow OS call yields `Unknown`
//! for that field instead of aborting startup. This module reads device
//! enumeration seams only — no environment variable, no file, no network, no
//! subprocess — and a real platform query is supplied through
//! [`HardwareProbe`] so the tests inject fakes.

use seeky_core::{
    CoreChoice, CpuInfo, GpuInfo, HardwareProfile, NpuInfo, Os, PowerState, ProbeCompleteness,
    ProbeField,
};

use seeky_core::CpuIsaLevel;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Per-field bound (`providers.probe_timeout_ms`, default 250 ms).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProbeBudget {
    /// Longest a single probe field may take.
    pub(crate) per_field: Duration,
}

impl Default for ProbeBudget {
    fn default() -> Self {
        Self {
            per_field: Duration::from_millis(250),
        }
    }
}

impl ProbeBudget {
    /// Per-field bound in milliseconds; zero is treated as the default so a
    /// misconfiguration cannot make every field time out.
    pub(crate) fn from_millis(millis: u64) -> Self {
        Self {
            per_field: Duration::from_millis(if millis == 0 { 250 } else { millis }),
        }
    }

    /// The whole-profile bound: twice the sum of the fields (R3).
    pub(crate) fn total(self) -> Duration {
        self.per_field * (2 * u32::try_from(ProbeField::ALL.len()).unwrap_or(4))
    }
}

/// The platform queries detection needs, one per probe field.
///
/// `None` means the query failed, is unsupported, or timed out; the caller
/// records the field as `Unknown` and never aborts.
pub(crate) trait HardwareProbe: Send + Sync {
    /// CPU description.
    fn cpu(&self) -> Option<CpuInfo>;
    /// NPUs present.
    fn npus(&self) -> Option<Vec<NpuInfo>>;
    /// GPUs present.
    fn gpus(&self) -> Option<Vec<GpuInfo>>;
    /// Power source.
    fn power(&self) -> Option<PowerState>;
}

/// The default probe: the processor and the GPUs, as the system describes them.
///
/// WP-5.1 ships no vendor device query, so NPU, GPU, and power report
/// `Unknown` (a `Partial` profile) rather than a guess. `Auto` is CPU-only
/// anyway until a measurement exists (SPEC-0012-R4), so an optimistic profile
/// would buy nothing and a fabricated one would violate P4.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PlatformProbe;

impl HardwareProbe for PlatformProbe {
    fn cpu(&self) -> Option<CpuInfo> {
        let topology = crate::cpu::cpu_topology();
        let count = |cores: usize| u16::try_from(cores).unwrap_or(u16::MAX);
        Some(CpuInfo {
            isa: compile_time_isa(),
            // The logical count when the system does not describe its cores.
            physical_cores: count(topology.physical_cores(CoreChoice::Any)),
            logical_cores: count(topology.logical_processors()),
        })
    }

    fn npus(&self) -> Option<Vec<NpuInfo>> {
        None
    }

    fn gpus(&self) -> Option<Vec<GpuInfo>> {
        super::gpu_probe::enumerate_platform_gpus()
    }

    fn power(&self) -> Option<PowerState> {
        None
    }
}

/// Instruction-set level known at compile time; informational only (§4.1).
fn compile_time_isa() -> CpuIsaLevel {
    if cfg!(target_arch = "aarch64") {
        #[cfg(target_feature = "dotprod")]
        {
            return CpuIsaLevel::NeonDotProd;
        }
        #[cfg(not(target_feature = "dotprod"))]
        {
            CpuIsaLevel::Neon
        }
    } else if cfg!(target_feature = "avx512f") {
        CpuIsaLevel::Avx512
    } else if cfg!(target_feature = "avx2") {
        CpuIsaLevel::Avx2
    } else {
        CpuIsaLevel::Baseline
    }
}

fn platform_os() -> Os {
    match std::env::consts::OS {
        "windows" => Os::Windows,
        "macos" => Os::MacOs,
        "linux" => Os::Linux,
        _ => Os::Other,
    }
}

fn platform_arch() -> seeky_core::Arch {
    match std::env::consts::ARCH {
        "x86_64" => seeky_core::Arch::X86_64,
        "aarch64" => seeky_core::Arch::Aarch64,
        _ => seeky_core::Arch::Other,
    }
}

/// Run one probe field on a worker thread, bounded by `limit`.
fn bounded<T: Send + 'static>(
    task: impl FnOnce() -> T + Send + 'static,
    limit: Duration,
) -> Option<T> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("seeky-hw-probe".to_string())
        .spawn(move || {
            let _ = sender.send(task());
        })
        .ok()?;
    let result = receiver.recv_timeout(limit).ok();
    if result.is_none() {
        // The probe is abandoned; its thread ends when the OS call returns.
        drop(handle);
    }
    result
}

/// Probe the hardware profile, bounded per field and overall (SPEC-0012-R3).
///
/// The whole profile is bounded at twice the sum of the fields; once that
/// deadline passes, every remaining field is `Unknown` without being probed.
pub(crate) fn detect_hardware(
    probe: Arc<dyn HardwareProbe>,
    budget: ProbeBudget,
) -> HardwareProfile {
    let deadline = Instant::now() + budget.total();
    let mut missing = Vec::new();

    let cpu = {
        let probe = Arc::clone(&probe);
        field(
            move || probe.cpu(),
            budget.per_field,
            deadline,
            ProbeField::Cpu,
            &mut missing,
        )
    };

    let npus = field(
        {
            let probe = Arc::clone(&probe);
            move || probe.npus()
        },
        budget.per_field,
        deadline,
        ProbeField::Npu,
        &mut missing,
    );

    let gpus = field(
        {
            let probe = Arc::clone(&probe);
            move || probe.gpus()
        },
        budget.per_field,
        deadline,
        ProbeField::Gpu,
        &mut missing,
    );

    let power = field(
        move || probe.power(),
        budget.per_field,
        deadline,
        ProbeField::Power,
        &mut missing,
    );

    let probed = if missing.is_empty() {
        ProbeCompleteness::Complete
    } else {
        ProbeCompleteness::Partial { missing }
    };

    HardwareProfile {
        os: platform_os(),
        arch: platform_arch(),
        cpu: cpu.unwrap_or(CpuInfo {
            isa: CpuIsaLevel::Baseline,
            physical_cores: 1,
            logical_cores: 1,
        }),
        npus: npus.unwrap_or_default(),
        gpus: gpus.unwrap_or_default(),
        power: power.unwrap_or(PowerState::Unknown),
        probed,
    }
}

/// One bounded field: `None` or a timeout records the field as missing.
fn field<T: Send + 'static>(
    task: impl FnOnce() -> Option<T> + Send + 'static,
    per_field: Duration,
    deadline: Instant,
    name: ProbeField,
    missing: &mut Vec<ProbeField>,
) -> Option<T> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        missing.push(name);
        return None;
    }
    let value = bounded(task, per_field.min(remaining)).flatten();
    if value.is_none() {
        missing.push(name);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{GpuVendor, NpuVendor};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    struct FakeProbe {
        npus: Option<Vec<NpuInfo>>,
        gpus: Option<Vec<GpuInfo>>,
        power: Option<PowerState>,
        slow_npu: Option<Duration>,
        slow_power: Option<Duration>,
        gate: Option<Mutex<mpsc::Receiver<()>>>,
        hits: Arc<AtomicUsize>,
    }

    impl FakeProbe {
        fn healthy() -> Self {
            Self {
                npus: Some(vec![NpuInfo {
                    vendor: NpuVendor::Intel,
                    device_name: "Intel AI Boost".to_string(),
                    driver_version: Some("32.0.100.3717".to_string()),
                    device_index: 0,
                }]),
                gpus: Some(vec![GpuInfo {
                    vendor: GpuVendor::Nvidia,
                    is_discrete: true,
                    device_index: 0,
                    device_name: None,
                    driver_version: None,
                }]),
                power: Some(PowerState::Battery),
                slow_npu: None,
                slow_power: None,
                gate: None,
                hits: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    impl HardwareProbe for FakeProbe {
        fn cpu(&self) -> Option<CpuInfo> {
            self.hits.fetch_add(1, Ordering::SeqCst);
            Some(CpuInfo {
                isa: CpuIsaLevel::Avx2,
                physical_cores: 8,
                logical_cores: 16,
            })
        }

        fn npus(&self) -> Option<Vec<NpuInfo>> {
            self.hits.fetch_add(1, Ordering::SeqCst);
            if let Some(duration) = self.slow_npu {
                std::thread::sleep(duration);
            }
            self.npus.clone()
        }

        fn gpus(&self) -> Option<Vec<GpuInfo>> {
            self.hits.fetch_add(1, Ordering::SeqCst);
            self.gpus.clone()
        }

        fn power(&self) -> Option<PowerState> {
            self.hits.fetch_add(1, Ordering::SeqCst);
            if let Some(gate) = &self.gate {
                // Wait for the test to finish serving a query; returning early
                // would hide a blocked query path.
                let _ = gate
                    .lock()
                    .map(|gate| gate.recv_timeout(Duration::from_secs(5)));
            }
            if let Some(duration) = self.slow_power {
                std::thread::sleep(duration);
            }
            self.power
        }
    }

    // SPEC-0012-R3
    #[test]
    fn hardware_probe_failure_is_isolated_per_field() {
        let probe = Arc::new(FakeProbe {
            gpus: None,
            ..FakeProbe::healthy()
        });
        let profile = detect_hardware(probe, ProbeBudget::from_millis(250));
        assert_eq!(
            profile.probed,
            ProbeCompleteness::Partial {
                missing: vec![ProbeField::Gpu]
            }
        );
        // Every other field still answered.
        assert_eq!(profile.cpu.logical_cores, 16);
        assert_eq!(profile.npus.len(), 1);
        assert_eq!(profile.power, PowerState::Battery);
        assert!(profile.gpus.is_empty());
    }

    // SPEC-0012-R3
    #[test]
    fn hardware_probe_times_out_at_the_configured_bound() {
        let probe = Arc::new(FakeProbe {
            slow_npu: Some(Duration::from_millis(1_500)),
            ..FakeProbe::healthy()
        });
        let started = Instant::now();
        let profile = detect_hardware(probe, ProbeBudget::from_millis(100));
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "the slow field is bounded, took {elapsed:?}"
        );
        assert!(
            profile.probed.missing().contains(&ProbeField::Npu),
            "a timed-out field is Unknown"
        );
        assert!(profile.npus.is_empty());
        // A slow field never delays the others beyond the per-field bound.
        assert_eq!(profile.power, PowerState::Battery);
        assert_eq!(profile.cpu.logical_cores, 16);
    }

    // SPEC-0012-R3
    #[test]
    fn hardware_probe_budget_bounds_the_whole_profile() {
        // Every field is slower than its share; the profile still returns, and
        // the later fields are simply not probed.
        let probe = Arc::new(FakeProbe {
            slow_npu: Some(Duration::from_millis(400)),
            slow_power: Some(Duration::from_millis(400)),
            ..FakeProbe::healthy()
        });
        let budget = ProbeBudget::from_millis(10);
        assert_eq!(budget.total(), Duration::from_millis(80));
        let started = Instant::now();
        let profile = detect_hardware(probe, budget);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(profile.probed.missing().contains(&ProbeField::Npu));
    }

    // SPEC-0012-R3
    #[test]
    fn default_platform_probe_reports_no_guessed_devices() {
        let profile = detect_hardware(Arc::new(PlatformProbe), ProbeBudget::default());
        assert!(profile.npus.is_empty(), "no vendor query in WP-5.1");
        for (idx, gpu) in profile.gpus.iter().enumerate() {
            assert_eq!(
                usize::from(gpu.device_index),
                idx,
                "reported GPUs must carry sequential indices"
            );
        }
        assert_eq!(profile.power, PowerState::Unknown);
        assert!(profile.cpu.logical_cores >= 1);
        assert!(
            profile.probed.missing().contains(&ProbeField::Power),
            "an unsupported query is reported, never guessed"
        );
    }

    #[test]
    fn the_probe_reports_physical_cores() {
        let cpu = PlatformProbe.cpu().expect("the processor");
        assert!(cpu.physical_cores >= 1);
        assert!(cpu.physical_cores <= cpu.logical_cores, "{cpu:?}");
    }

    // SPEC-0012-R3
    #[test]
    fn hardware_probe_has_no_file_or_network_access() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/provider")
            .join("probe.rs");
        let source = std::fs::read_to_string(&path).expect("read probe source");
        let text = source.split("#[cfg(test)]").next().unwrap_or_default();
        // Detection reads device enumeration seams only: no file, no network,
        // no subprocess shell, no environment variable.
        for banned in [
            concat!("std::fs", "::"),
            concat!("std::", "net"),
            concat!("std::process", "::"),
            concat!("env", "::var"),
            concat!("Command", "::new"),
        ] {
            assert!(
                !text.contains(banned),
                "{} must not contain {banned}",
                path.display()
            );
        }
    }
}
