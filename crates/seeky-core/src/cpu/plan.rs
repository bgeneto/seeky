//! How many threads each speed mode gets, and where they should run.

use super::{CoreChoice, CpuTopology, ThreadPlacement, ThreadPlan, ThreadQuality};
use crate::{GovernorMode, Processor};

/// The most threads of the default mode. 4 is the first candidate of the plan
/// 2026-12-27-economical-and-full-speed-modes; the report of its step S2.5
/// decides it.
const DEFAULT_MAX_THREADS: usize = 4;

/// The threads for indexing work of `mode` that runs on `processor`.
#[must_use]
pub fn thread_plan(topology: &CpuTopology, mode: GovernorMode, processor: Processor) -> ThreadPlan {
    let plan = match mode {
        // A paused engine runs nothing, so it needs no plan of its own.
        GovernorMode::Default | GovernorMode::Paused => economical(topology),
        GovernorMode::FullSpeed => full_speed(topology),
    };
    match processor {
        Processor::Cpu => plan,
        // The card does the work: more threads would only wait for it.
        Processor::Gpu => ThreadPlan { threads: 1, ..plan },
    }
}

/// A few threads that need little energy and leave the computer to its user.
fn economical(topology: &CpuTopology) -> ThreadPlan {
    let (threads, cores) = if topology.is_hybrid() {
        let efficient = topology.physical_cores(CoreChoice::Efficient);
        (efficient, CoreChoice::Efficient)
    } else {
        // All cores are alike, so leave at least half of them free.
        let half = topology.physical_cores(CoreChoice::Any) / 2;
        (half.max(1), CoreChoice::Any)
    };
    plan(threads.min(DEFAULT_MAX_THREADS), cores, ThreadQuality::Eco)
}

/// One thread for each physical core.
fn full_speed(topology: &CpuTopology) -> ThreadPlan {
    // A wish, not a limit: the threads outnumber the performance cores, and
    // the system fills these first.
    let cores = if topology.is_hybrid() {
        CoreChoice::Performance
    } else {
        CoreChoice::Any
    };
    let threads = topology.physical_cores(CoreChoice::Any);
    plan(threads, cores, ThreadQuality::High)
}

fn plan(threads: usize, cores: CoreChoice, quality: ThreadQuality) -> ThreadPlan {
    ThreadPlan {
        threads,
        placement: ThreadPlacement {
            cores,
            quality,
            // Naming the cores is a fallback that only a run can call for.
            cpu_sets: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LogicalCpu;

    const PROCESSORS: [Processor; 2] = [Processor::Cpu, Processor::Gpu];

    /// A made-up processor from `(class, logical processors)` of each core, in
    /// the order of the processor numbers.
    fn processor(cores: &[(u8, usize)]) -> CpuTopology {
        let mut cpus = Vec::new();
        for (core, &(class, logical)) in (0..).zip(cores) {
            for _ in 0..logical {
                let number = u8::try_from(cpus.len()).expect("fewer than 256 processors");
                cpus.push(LogicalCpu {
                    id: 256 + u32::from(number),
                    group: 0,
                    number,
                    core,
                    class,
                });
            }
        }
        CpuTopology::new(cpus)
    }

    /// 8 performance and 16 efficient cores, numbered as on a measured Intel
    /// processor: the performance cores are not the first ones.
    fn intel_hybrid() -> CpuTopology {
        let cores: Vec<(u8, usize)> = (0..24)
            .map(|number| match number {
                0 | 1 | 10..=13 | 22 | 23 => (1, 1),
                _ => (0, 1),
            })
            .collect();
        processor(&cores)
    }

    /// 4 performance, 8 efficient, and 2 low-power efficient cores.
    fn three_classes() -> CpuTopology {
        processor(&[vec![(2, 2); 4], vec![(1, 1); 8], vec![(0, 1); 2]].concat())
    }

    /// 8 cores with 2 logical processors each.
    fn one_class() -> CpuTopology {
        processor(&[(0, 2); 8])
    }

    fn on_cpu(topology: &CpuTopology, mode: GovernorMode) -> ThreadPlan {
        thread_plan(topology, mode, Processor::Cpu)
    }

    #[test]
    fn default_plan_prefers_efficient_cores() {
        assert_eq!(
            on_cpu(&intel_hybrid(), GovernorMode::Default),
            plan(4, CoreChoice::Efficient, ThreadQuality::Eco)
        );

        let two_efficient = processor(&[(1, 2), (1, 2), (1, 2), (1, 2), (0, 1), (0, 1)]);
        assert_eq!(
            on_cpu(&two_efficient, GovernorMode::Default),
            plan(2, CoreChoice::Efficient, ThreadQuality::Eco)
        );
    }

    #[test]
    fn default_plan_on_one_class_uses_few_threads() {
        assert_eq!(
            on_cpu(&one_class(), GovernorMode::Default),
            plan(4, CoreChoice::Any, ThreadQuality::Eco)
        );
        assert_eq!(
            on_cpu(&processor(&[(0, 4); 2]), GovernorMode::Default),
            plan(1, CoreChoice::Any, ThreadQuality::Eco)
        );
        // Half of the physical cores, not of the logical processors.
        assert_eq!(
            on_cpu(&processor(&[(0, 2); 6]), GovernorMode::Default),
            plan(3, CoreChoice::Any, ThreadQuality::Eco)
        );
    }

    #[test]
    fn full_plan_prefers_performance_cores() {
        assert_eq!(
            on_cpu(&intel_hybrid(), GovernorMode::FullSpeed),
            plan(24, CoreChoice::Performance, ThreadQuality::High)
        );
        assert_eq!(
            on_cpu(&one_class(), GovernorMode::FullSpeed),
            plan(8, CoreChoice::Any, ThreadQuality::High)
        );
    }

    #[test]
    fn a_processor_with_three_classes_has_a_plan() {
        let topology = three_classes();

        assert_eq!(topology.physical_cores(CoreChoice::Efficient), 10);
        assert_eq!(
            on_cpu(&topology, GovernorMode::Default),
            plan(4, CoreChoice::Efficient, ThreadQuality::Eco)
        );
        assert_eq!(
            on_cpu(&topology, GovernorMode::FullSpeed),
            plan(14, CoreChoice::Performance, ThreadQuality::High)
        );

        // The default counts the cores of both lower classes.
        let small = processor(&[(2, 2), (1, 1), (0, 1), (0, 1)]);
        assert_eq!(
            on_cpu(&small, GovernorMode::Default),
            plan(3, CoreChoice::Efficient, ThreadQuality::Eco)
        );
    }

    #[test]
    fn an_unknown_processor_has_a_plan() {
        let unknown = CpuTopology::unknown(12);

        assert_eq!(
            on_cpu(&unknown, GovernorMode::Default),
            plan(4, CoreChoice::Any, ThreadQuality::Eco)
        );
        assert_eq!(
            on_cpu(&unknown, GovernorMode::FullSpeed),
            plan(12, CoreChoice::Any, ThreadQuality::High)
        );
        assert_eq!(
            on_cpu(&CpuTopology::unknown(1), GovernorMode::Default),
            plan(1, CoreChoice::Any, ThreadQuality::Eco)
        );
    }

    #[test]
    fn work_on_the_card_gets_one_thread() {
        for topology in [intel_hybrid(), one_class(), CpuTopology::unknown(12)] {
            for mode in GovernorMode::ALL {
                let card = thread_plan(&topology, mode, Processor::Gpu);

                assert_eq!(card.threads, 1, "{mode:?}");
                assert_eq!(
                    card.placement,
                    on_cpu(&topology, mode).placement,
                    "{mode:?}"
                );
            }
        }
    }

    #[test]
    fn a_paused_engine_has_the_plan_of_the_default() {
        for topology in [
            intel_hybrid(),
            three_classes(),
            one_class(),
            CpuTopology::unknown(12),
        ] {
            for on in PROCESSORS {
                assert_eq!(
                    thread_plan(&topology, GovernorMode::Paused, on),
                    thread_plan(&topology, GovernorMode::Default, on)
                );
            }
        }
    }

    #[test]
    fn a_plan_never_exceeds_the_processor() {
        let mut topologies = vec![CpuTopology::new(Vec::new())];
        for cores in 0..=64_u8 {
            topologies.push(CpuTopology::unknown(usize::from(cores)));
            for logical in 1..=2 {
                for classes in 1..=3 {
                    let made_up: Vec<(u8, usize)> =
                        (0..cores).map(|core| (core % classes, logical)).collect();
                    topologies.push(processor(&made_up));
                }
            }
        }

        for topology in &topologies {
            for mode in GovernorMode::ALL {
                for on in PROCESSORS {
                    let threads = thread_plan(topology, mode, on).threads;

                    assert!(
                        (1..=topology.logical_processors()).contains(&threads),
                        "{threads} threads for {mode:?} on {on:?}: {topology:?}"
                    );
                }
            }
        }
    }
}
