//! Wall-clock lane throughput (SPEC-0007 §4.4, R14).
//!
//! The rate a user reads next to a lane's `pending` count must let them
//! divide one by the other and get the real time left. So it is measured the
//! same way the backlog drains: **jobs that left the queue, divided by the
//! wall-clock seconds they took**, over a short sliding window. Everything
//! between jobs (queue reads, commit waits, a governor pause, one slow file
//! blocking the lane) is inside the denominator.
//!
//! The previous figure averaged each job's own speed (`work / busy time`).
//! That is a service rate, not a throughput: a thousand 1 ms jobs and one
//! five-second PDF averaged to roughly 800/s while the lane actually drained
//! a handful of files per second, and it stayed frozen after the lane stalled.
//!
//! The meter is pure: the caller passes the clock reading, so tests fake it.

use std::collections::VecDeque;

/// Settled jobs older than this no longer count toward the rate.
pub(crate) const RATE_WINDOW_MS: i64 = 10_000;

/// The shortest span a rate is divided by.
///
/// Right after a lane starts, a handful of jobs over a few milliseconds would
/// read as thousands per second. Dividing by at least one second means the
/// figure can understate a burst but never overstates the drain.
pub(crate) const RATE_MIN_SPAN_MS: i64 = 1_000;

/// One lane's sliding-window throughput meter.
#[derive(Debug, Default)]
pub(crate) struct RateMeter {
    /// `(settled_at_ms, jobs)`, oldest first.
    settled: VecDeque<(i64, u32)>,
    /// When the current busy period began: the first claim after the lane
    /// was last idle. `None` while the lane is idle.
    busy_since_ms: Option<i64>,
}

impl RateMeter {
    /// A lane claimed a job. Opens a busy period if none is open, so the
    /// first job's own duration is inside the measured span.
    pub(crate) fn start(&mut self, now_ms: i64) {
        if self.busy_since_ms.is_none() {
            self.busy_since_ms = Some(now_ms);
        }
    }

    /// `jobs` left the queue (done, skipped, or failed for good).
    pub(crate) fn settle(&mut self, now_ms: i64, jobs: u32) {
        if self
            .settled
            .back()
            .is_some_and(|(last_ms, _)| now_ms < *last_ms)
        {
            // The wall clock moved backwards: nothing measured before it can
            // be trusted, so start over rather than divide by a negative span.
            self.settled.clear();
            self.busy_since_ms = Some(now_ms);
        }
        self.start(now_ms);
        self.settled.push_back((now_ms, jobs));
        self.prune(now_ms);
    }

    /// The lane has nothing pending and nothing in flight: the rate is zero.
    pub(crate) fn stop(&mut self) {
        self.busy_since_ms = None;
        self.settled.clear();
    }

    /// Jobs settled per wall-clock second over the recent window; `0` when
    /// idle or when nothing settled lately.
    pub(crate) fn per_second(&self, now_ms: i64) -> f32 {
        let Some(since_ms) = self.busy_since_ms else {
            return 0.0;
        };
        if now_ms < since_ms {
            return 0.0;
        }
        // The window is half-open, `(now - window, now]`, so a steady drain is
        // not counted over eleven buckets' worth of a ten-second span; the busy
        // period's own start is inclusive.
        let horizon_ms = now_ms - RATE_WINDOW_MS;
        let jobs: u64 = self
            .settled
            .iter()
            .filter(|(settled_ms, _)| {
                *settled_ms > horizon_ms && *settled_ms >= since_ms && *settled_ms <= now_ms
            })
            .map(|(_, jobs)| u64::from(*jobs))
            .sum();
        if jobs == 0 {
            return 0.0;
        }
        let span_ms = (now_ms - horizon_ms.max(since_ms)).max(RATE_MIN_SPAN_MS);
        (jobs as f64 * 1_000.0 / span_ms as f64) as f32
    }

    fn prune(&mut self, now_ms: i64) {
        let horizon_ms = now_ms - RATE_WINDOW_MS;
        while self
            .settled
            .front()
            .is_some_and(|(settled_ms, _)| *settled_ms <= horizon_ms)
        {
            self.settled.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    //! SPEC-0007-R14: the lane rate is wall-clock throughput, `0` when idle,
    //! and it never reads higher than the queue actually drained.

    use super::*;

    #[test]
    fn idle_meter_reports_zero() {
        let meter = RateMeter::default();
        assert_eq!(meter.per_second(50_000), 0.0);
    }

    // The reported bug: 3,582 files pending, "1,197.6/s" shown, minutes to
    // drain. Jobs that each run in ~1 ms but are separated by stalls must read
    // as the files-per-wall-second they really are.
    #[test]
    fn fast_jobs_with_stalls_report_wall_clock_rate_not_per_job_speed() {
        let mut meter = RateMeter::default();
        meter.start(0);
        // 100 jobs settle in the first 100 ms, then the lane stalls.
        for ms in 1..=100 {
            meter.settle(ms, 1);
        }
        // Ten seconds in, the lane drained 100 files in 10 s: 10/s, not the
        // ~1,000/s the 1 ms per-job speed would suggest.
        let rate = meter.per_second(10_000);
        assert!((rate - 10.0).abs() < 0.01, "rate was {rate}");
    }

    #[test]
    fn rate_decays_to_zero_when_nothing_settles() {
        let mut meter = RateMeter::default();
        meter.start(0);
        for ms in 1..=50 {
            meter.settle(ms, 1);
        }
        assert!(meter.per_second(1_000) > 0.0);
        // One stuck job for longer than the window: the old EWMA kept the
        // last value forever.
        assert_eq!(meter.per_second(60_000), 0.0);
    }

    #[test]
    fn short_bursts_never_overstate_the_rate() {
        let mut meter = RateMeter::default();
        meter.start(0);
        meter.settle(2, 1);
        meter.settle(4, 1);
        // Two files in 5 ms would be 400/s; the one-second floor reads 2/s.
        assert_eq!(meter.per_second(5), 2.0);
    }

    #[test]
    fn stopping_the_lane_resets_the_rate_to_zero() {
        let mut meter = RateMeter::default();
        meter.start(0);
        meter.settle(500, 3);
        assert!(meter.per_second(1_000) > 0.0);
        meter.stop();
        assert_eq!(meter.per_second(1_000), 0.0);
    }

    #[test]
    fn a_new_busy_period_does_not_inherit_the_previous_one() {
        let mut meter = RateMeter::default();
        meter.start(0);
        meter.settle(900, 500);
        meter.stop();
        meter.start(100_000);
        meter.settle(100_500, 1);
        // One file in the new period, measured over the floor span.
        assert_eq!(meter.per_second(101_000), 1.0);
    }

    #[test]
    fn steady_drain_reads_the_steady_rate() {
        let mut meter = RateMeter::default();
        meter.start(0);
        // 5 files every second for 30 s.
        for second in 1..=30 {
            meter.settle(second * 1_000, 5);
        }
        // The window is (20_000, 30_000]: ten buckets of 5 files over 10 s.
        let rate = meter.per_second(30_000);
        assert!((rate - 5.0).abs() < 0.01, "rate was {rate}");
    }

    #[test]
    fn a_backwards_clock_never_inflates_the_rate() {
        let mut meter = RateMeter::default();
        meter.start(100_000);
        for step in 1..=10 {
            meter.settle(100_000 + step * 100, 1);
        }
        // The wall clock jumps 9 s back: the old samples are discarded, and
        // a read before the busy period began is zero.
        meter.settle(91_000, 1);
        assert!(meter.per_second(91_500) <= 1.0);
        assert_eq!(meter.per_second(50_000), 0.0);
    }

    #[test]
    fn the_window_forgets_old_settlements() {
        let mut meter = RateMeter::default();
        meter.start(0);
        meter.settle(1_000, 1_000);
        meter.settle(20_000, 1);
        // The 1,000 files settled 19 s ago are outside the 10 s window.
        let rate = meter.per_second(20_000);
        assert!((rate - 0.1).abs() < 1e-6, "rate was {rate}");
    }
}
