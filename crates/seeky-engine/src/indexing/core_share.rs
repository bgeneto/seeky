//! Counts on which kind of core the lanes did their work in the default mode
//! (SPEC-0007-R78). It asks the system nothing: the governor brings the samples.

use seeky_core::Lane;

/// The first samples of a default mode, which decide whether the system must be
/// told the efficient cores.
const FIRST_SAMPLES: u64 = 64;
/// With a smaller share of them on efficient cores, it must.
const WANTED_PERCENT: u8 = 80;

/// Samples of where work ran.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct CoreSamples {
    efficient: u64,
    all: u64,
}

impl CoreSamples {
    fn add(&mut self, efficient: bool) {
        self.efficient += u64::from(efficient);
        self.all += 1;
    }

    /// What was counted after `earlier`.
    pub(crate) fn since(self, earlier: Self) -> Self {
        Self {
            efficient: self.efficient.saturating_sub(earlier.efficient),
            all: self.all.saturating_sub(earlier.all),
        }
    }

    /// The share on efficient cores in whole percent, rounded down; `None`
    /// without a sample.
    pub(crate) fn percent(self) -> Option<u8> {
        (self.efficient * 100)
            .checked_div(self.all)
            .and_then(|percent| u8::try_from(percent).ok())
    }
}

/// The count of the lanes, and what it decided for the default mode in force.
#[derive(Debug, Default)]
pub(crate) struct CoreShare {
    /// Each lane since the engine started: fast, semantic, visual. A summary
    /// takes the difference to the one before.
    lanes: [CoreSamples; 3],
    /// All lanes since the default mode began.
    mode: CoreSamples,
    cpu_sets: bool,
}

impl CoreShare {
    /// A default mode begins: its first samples are counted again.
    pub(crate) fn start_mode(&mut self) {
        self.mode = CoreSamples::default();
        self.cpu_sets = false;
    }

    /// Counts one sample. `Some(share)` when it is the last of the first ones
    /// and too few of them were on efficient cores: from now on the cores are
    /// named. This happens at most once in a mode.
    pub(crate) fn add(&mut self, lane: Lane, efficient: bool) -> Option<u8> {
        let lane = match lane {
            Lane::Fast => 0,
            Lane::Semantic => 1,
            Lane::Visual => 2,
        };
        self.lanes[lane].add(efficient);
        self.mode.add(efficient);
        if self.mode.all != FIRST_SAMPLES {
            return None;
        }
        let share = self.mode.percent()?;
        self.cpu_sets = share < WANTED_PERCENT;
        self.cpu_sets.then_some(share)
    }

    /// Whether the efficient cores are to be named in this mode.
    pub(crate) fn cpu_sets(&self) -> bool {
        self.cpu_sets
    }

    pub(crate) fn lanes(&self) -> [CoreSamples; 3] {
        self.lanes
    }

    /// The share of all lanes since the default mode began.
    pub(crate) fn mode_percent(&self) -> Option<u8> {
        self.mode.percent()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `efficient` good samples and then bad ones up to `all`, and returns
    /// each answer with the number of its sample.
    fn feed(share: &mut CoreShare, efficient: u64, all: u64) -> Vec<(u64, u8)> {
        (1..=all)
            .filter_map(|sample| {
                let answer = share.add(Lane::Semantic, sample <= efficient);
                answer.map(|percent| (sample, percent))
            })
            .collect()
    }

    // SPEC-0007-R78: 52 of 64 are 81 %, 51 are less than 80 %.
    #[test]
    fn the_first_samples_decide_once() {
        let mut share = CoreShare::default();
        assert_eq!(feed(&mut share, 52, 500), []);
        assert!(!share.cpu_sets());

        let mut share = CoreShare::default();
        assert_eq!(feed(&mut share, 51, 500), [(64, 79)]);
        assert!(share.cpu_sets());
    }

    // SPEC-0007-R78, SPEC-0017-R18
    #[test]
    fn a_new_mode_counts_again_and_keeps_the_lanes() {
        let mut share = CoreShare::default();
        assert_eq!(share.mode_percent(), None);
        assert_eq!(feed(&mut share, 0, 64), [(64, 0)]);
        let before = share.lanes();

        share.start_mode();
        assert!(!share.cpu_sets());
        assert_eq!(share.mode_percent(), None);
        assert_eq!(share.lanes(), before);

        assert_eq!(share.add(Lane::Fast, true), None);
        let [fast, semantic, visual] = share.lanes();
        assert_eq!(fast.since(before[0]).percent(), Some(100));
        assert_eq!(semantic.since(before[1]).percent(), None);
        assert_eq!(visual.percent(), None);
        assert_eq!(share.mode_percent(), Some(100));
    }
}
