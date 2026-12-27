//! The processor as the system describes it, and the threads that each speed
//! mode of the indexing gets (plan 2026-12-27-economical-and-full-speed-modes).
//!
//! Nothing here asks for a brand or a model name, and nothing guesses from the
//! number of a processor: on one measured hybrid processor the performance
//! cores are 0, 1, 10 to 13, 22, and 23.

mod plan;

pub use plan::thread_plan;

/// One logical processor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogicalCpu {
    /// What the system calls it when a thread asks for some processors.
    pub id: u32,
    /// Processor group, and the number inside the group.
    pub group: u16,
    pub number: u8,
    /// Logical processors with the same value share a physical core. The value
    /// is unique over all groups.
    pub core: u32,
    /// Efficiency class: a higher one is faster and needs more energy.
    pub class: u8,
}

/// Which cores a piece of work wants.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CoreChoice {
    /// No wish.
    #[default]
    Any,
    /// Every class but the highest.
    Efficient,
    /// The highest class.
    Performance,
}

/// What the system should weigh for a thread: energy or speed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ThreadQuality {
    /// The system decides, as for a thread that never asked.
    #[default]
    System,
    /// Energy first, at a priority below normal.
    Eco,
    /// Speed first, also while the window is minimized.
    High,
}

/// How a thread asks for its place. The default asks for nothing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ThreadPlacement {
    /// Where the work should run.
    pub cores: CoreChoice,
    pub quality: ThreadQuality,
    /// Also name these cores to the system. Without it only `quality` tells it,
    /// which is enough on Windows 11. It is a preference and never a limit.
    pub cpu_sets: bool,
}

/// The threads of one kind of indexing work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThreadPlan {
    /// At least 1.
    pub threads: usize,
    pub placement: ThreadPlacement,
}

/// Asks the system for a place for the calling thread.
pub trait ThreadPlacer: Send + Sync {
    /// Whether the system took every wish. Work runs on any core, so a caller
    /// may ignore `false`.
    fn place(&self, placement: ThreadPlacement) -> bool;

    /// The kind of core that runs the calling thread now: `Efficient` or
    /// `Performance`. `None` when all cores are alike or the system does not
    /// say.
    fn current_core(&self) -> Option<CoreChoice>;
}

/// The logical processors of this computer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CpuTopology {
    /// Empty when the system did not describe them.
    cpus: Vec<LogicalCpu>,
    logical: usize,
}

impl CpuTopology {
    /// From a description of the system. Without a processor in it, the result
    /// is that of one unknown processor.
    #[must_use]
    pub fn new(cpus: Vec<LogicalCpu>) -> Self {
        let logical = cpus.len().max(1);
        Self { cpus, logical }
    }

    /// Only the number of logical processors is known.
    #[must_use]
    pub fn unknown(logical: usize) -> Self {
        Self {
            cpus: Vec::new(),
            logical: logical.max(1),
        }
    }

    #[must_use]
    pub fn is_known(&self) -> bool {
        !self.cpus.is_empty()
    }

    #[must_use]
    pub fn logical_processors(&self) -> usize {
        self.logical
    }

    /// Physical cores of `choice`. For an unknown processor, the logical count
    /// whatever the choice; 0 when no core is of that kind.
    #[must_use]
    pub fn physical_cores(&self, choice: CoreChoice) -> usize {
        if !self.is_known() {
            return self.logical;
        }
        let mut cores: Vec<u32> = self.matching(choice).map(|cpu| cpu.core).collect();
        cores.sort_unstable();
        cores.dedup();
        cores.len()
    }

    /// Whether some cores are more efficient than others.
    #[must_use]
    pub fn is_hybrid(&self) -> bool {
        self.matching(CoreChoice::Efficient).next().is_some()
    }

    /// The system's names of the processors of `choice`.
    #[must_use]
    pub fn ids(&self, choice: CoreChoice) -> Vec<u32> {
        self.matching(choice).map(|cpu| cpu.id).collect()
    }

    /// The kind of core behind one processor number, `None` when all are alike
    /// or the number is not known.
    #[must_use]
    pub fn kind_of(&self, group: u16, number: u8) -> Option<CoreChoice> {
        if !self.is_hybrid() {
            return None;
        }
        let cpu = self
            .cpus
            .iter()
            .find(|cpu| cpu.group == group && cpu.number == number)?;
        Some(if cpu.class == self.highest_class() {
            CoreChoice::Performance
        } else {
            CoreChoice::Efficient
        })
    }

    fn highest_class(&self) -> u8 {
        self.cpus.iter().map(|cpu| cpu.class).max().unwrap_or(0)
    }

    /// On a processor with one class, every core is a performance core and none
    /// is an efficient one.
    fn matching(&self, choice: CoreChoice) -> impl Iterator<Item = &LogicalCpu> {
        let highest = self.highest_class();
        self.cpus.iter().filter(move |cpu| match choice {
            CoreChoice::Any => true,
            CoreChoice::Efficient => cpu.class < highest,
            CoreChoice::Performance => cpu.class == highest,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cpu(group: u16, number: u8, core: u32, class: u8) -> LogicalCpu {
        LogicalCpu {
            // Like Windows, whose names of processors are not their numbers.
            id: 256 + u32::from(group) * 64 + u32::from(number),
            group,
            number,
            core,
            class,
        }
    }

    /// Two performance cores with two logical processors each, then three
    /// efficient cores with one each.
    fn hybrid() -> CpuTopology {
        CpuTopology::new(vec![
            cpu(0, 0, 0, 1),
            cpu(0, 1, 0, 1),
            cpu(0, 2, 1, 1),
            cpu(0, 3, 1, 1),
            cpu(0, 4, 2, 0),
            cpu(0, 5, 3, 0),
            cpu(0, 6, 4, 0),
        ])
    }

    #[test]
    fn physical_cores_are_not_logical_processors() {
        let topology = hybrid();

        assert_eq!(topology.logical_processors(), 7);
        assert_eq!(topology.physical_cores(CoreChoice::Any), 5);
        assert_eq!(topology.physical_cores(CoreChoice::Performance), 2);
        assert_eq!(topology.physical_cores(CoreChoice::Efficient), 3);
    }

    #[test]
    fn an_unknown_processor_counts_its_logical_processors() {
        let unknown = CpuTopology::unknown(12);

        assert!(!unknown.is_known());
        assert!(!unknown.is_hybrid());
        assert_eq!(unknown.logical_processors(), 12);
        for choice in [
            CoreChoice::Any,
            CoreChoice::Efficient,
            CoreChoice::Performance,
        ] {
            assert_eq!(unknown.physical_cores(choice), 12);
            assert!(unknown.ids(choice).is_empty());
        }
        assert_eq!(CpuTopology::unknown(0).logical_processors(), 1);
        assert_eq!(CpuTopology::new(Vec::new()), CpuTopology::unknown(1));
    }

    #[test]
    fn kind_of_tells_performance_from_efficient() {
        let topology = hybrid();
        assert_eq!(topology.kind_of(0, 1), Some(CoreChoice::Performance));
        assert_eq!(topology.kind_of(0, 4), Some(CoreChoice::Efficient));
        assert_eq!(topology.kind_of(0, 7), None);
        assert_eq!(topology.kind_of(1, 1), None);

        let two_groups = CpuTopology::new(vec![cpu(0, 0, 0, 0), cpu(1, 0, 1, 1)]);
        assert_eq!(two_groups.kind_of(0, 0), Some(CoreChoice::Efficient));
        assert_eq!(two_groups.kind_of(1, 0), Some(CoreChoice::Performance));

        let one_class = CpuTopology::new(vec![cpu(0, 0, 0, 1), cpu(0, 1, 1, 1)]);
        assert!(!one_class.is_hybrid());
        assert_eq!(one_class.kind_of(0, 0), None);
    }

    #[test]
    fn ids_name_the_processors_of_a_choice() {
        let topology = hybrid();

        assert_eq!(topology.ids(CoreChoice::Performance), [256, 257, 258, 259]);
        assert_eq!(topology.ids(CoreChoice::Efficient), [260, 261, 262]);
        assert_eq!(topology.ids(CoreChoice::Any).len(), 7);

        let one_class = CpuTopology::new(vec![cpu(0, 0, 0, 0), cpu(0, 1, 1, 0)]);
        assert_eq!(one_class.ids(CoreChoice::Performance), [256, 257]);
        assert!(one_class.ids(CoreChoice::Efficient).is_empty());
    }
}
