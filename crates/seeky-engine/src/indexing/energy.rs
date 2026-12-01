//! The energy and battery policy (SPEC-0007-R2, R5, §5.1, §5.8; WP-8.5).
//!
//! The policy is a pure function of the governor mode, the previous and the
//! newly observed power source, and the configured battery behaviour, so it is
//! deterministic and testable without hardware. The governor applies its
//! decision; this module never touches governor state, providers, or models
//! (SPEC-0007-R7).
//!
//! - AC loss ends `full_speed` (R5). Only a *transition* to battery counts:
//!   starting `full_speed` while already on battery is allowed (§5.1), so a
//!   later observation of the same battery state never ends it.
//! - `pause_semantic` pauses only the semantic lane, and only in `default`
//!   (§5.8): `full_speed` may keep indexing on battery (ADR-0025 item 4), and
//!   `paused` already stops every lane.
//! - `Unknown` behaves as AC and never pauses (§5.8).

use seeky_core::{BatteryBehavior, GovernorMode, PowerSource};
use std::sync::Mutex;

/// How often the lanes re-read the power source, in milliseconds.
///
/// One read per second bounds the delay between unplugging and the R5
/// downgrade while keeping the OS call off every job's path.
pub const POWER_POLL_INTERVAL_MS: i64 = 1_000;

/// What the governor must do after one power observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnergyDecision {
    /// The mode after the observation.
    pub mode: GovernorMode,
    /// `true` when AC loss ended `full_speed` (reason `power_lost`, R5).
    pub power_lost: bool,
    /// Whether the battery policy pauses the semantic lane.
    pub pause_semantic: bool,
}

/// Decide the mode and the semantic-lane battery pause for one observation.
///
/// `previous` is the power source the governor last recorded, `observed` the
/// one read now. Pass the same value twice for an observation that is not a
/// transition (for example right after a user mode change).
#[must_use]
pub fn decide_energy(
    mode: GovernorMode,
    previous: PowerSource,
    observed: PowerSource,
    behavior: BatteryBehavior,
) -> EnergyDecision {
    let power_lost =
        mode == GovernorMode::FullSpeed && observed.is_battery() && !previous.is_battery();
    let mode = if power_lost {
        GovernorMode::Default
    } else {
        mode
    };
    let pause_semantic = mode == GovernorMode::Default
        && observed.is_battery()
        && behavior == BatteryBehavior::PauseSemantic;
    EnergyDecision {
        mode,
        power_lost,
        pause_semantic,
    }
}

/// A rate limit for power reads over the injected clock.
#[derive(Debug)]
pub struct PowerPoll {
    interval_ms: i64,
    last_ms: Mutex<Option<i64>>,
}

impl PowerPoll {
    /// A poll that is due at most once per `interval_ms` (at least 1 ms).
    #[must_use]
    pub fn new(interval_ms: i64) -> Self {
        Self {
            interval_ms: interval_ms.max(1),
            last_ms: Mutex::new(None),
        }
    }

    /// Whether a read is due at `now_ms`; a due poll records `now_ms`.
    ///
    /// The first call is always due. A clock that moves backwards makes the
    /// next call due, so a clock jump never stalls power reads.
    pub fn due(&self, now_ms: i64) -> bool {
        let Ok(mut last) = self.last_ms.lock() else {
            return true;
        };
        let due = match *last {
            None => true,
            Some(previous) => now_ms < previous || now_ms - previous >= self.interval_ms,
        };
        if due {
            *last = Some(now_ms);
        }
        due
    }
}

impl Default for PowerPoll {
    fn default() -> Self {
        Self::new(POWER_POLL_INTERVAL_MS)
    }
}

/// `SYSTEM_POWER_STATUS.BatteryFlag` bit for "no system battery".
const NO_SYSTEM_BATTERY: u8 = 128;
/// `SYSTEM_POWER_STATUS.BatteryFlag` value for "unable to read".
const BATTERY_FLAG_UNKNOWN: u8 = 255;

/// Map Windows `SYSTEM_POWER_STATUS` fields to a [`PowerSource`].
///
/// `ACLineStatus` is 0 (offline), 1 (online), or 255 (unknown). A machine
/// that reports no system battery is on mains power whatever the line status
/// says; an unreadable state is `Unknown`, which behaves as AC.
#[must_use]
pub fn classify_windows_power(ac_line_status: u8, battery_flag: u8) -> PowerSource {
    if battery_flag != BATTERY_FLAG_UNKNOWN && battery_flag & NO_SYSTEM_BATTERY != 0 {
        return PowerSource::Ac;
    }
    match ac_line_status {
        0 => PowerSource::Battery,
        1 => PowerSource::Ac,
        _ => PowerSource::Unknown,
    }
}

/// The machine's power source as the operating system reports it.
///
/// Windows reads `GetSystemPowerStatus`; a failed read and every other
/// platform report [`PowerSource::Unknown`], which behaves as AC and never
/// pauses (SPEC-0007 §5.8).
#[derive(Debug, Default)]
pub struct SystemPower;

impl super::PowerStatus for SystemPower {
    fn current(&self) -> PowerSource {
        #[cfg(windows)]
        {
            match platform::read() {
                Some((ac_line_status, battery_flag)) => {
                    classify_windows_power(ac_line_status, battery_flag)
                }
                None => PowerSource::Unknown,
            }
        }
        #[cfg(not(windows))]
        {
            PowerSource::Unknown
        }
    }
}

#[cfg(windows)]
mod platform {
    /// `SYSTEM_POWER_STATUS` (winbase.h); field order and widths are ABI.
    #[repr(C)]
    #[derive(Default)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }

    // SAFETY: the declaration matches `BOOL GetSystemPowerStatus(
    // LPSYSTEM_POWER_STATUS)` in winbase.h (kernel32): one pointer argument,
    // a 32-bit `BOOL` result, the `system` calling convention. Audited in
    // SPEC-0001 §5.3.
    #[allow(unsafe_code)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }

    /// `(ACLineStatus, BatteryFlag)`, or `None` when the call fails.
    #[allow(unsafe_code)]
    pub(super) fn read() -> Option<(u8, u8)> {
        let mut status = SystemPowerStatus::default();
        // SAFETY: `GetSystemPowerStatus` writes only into the caller-owned
        // `SYSTEM_POWER_STATUS` it is given; `status` is a live,
        // zero-initialised local with the documented `#[repr(C)]` layout, the
        // pointer is valid and exclusive for the call, and nothing retains it
        // afterwards. The function takes no handle and has no other effect.
        // Audited in SPEC-0001 §5.3.
        let ok = unsafe { GetSystemPowerStatus(&raw mut status) };
        (ok != 0).then_some((status.ac_line_status, status.battery_flag))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_line_with_unknown_battery_is_unknown() {
        assert_eq!(classify_windows_power(255, 255), PowerSource::Unknown);
    }

    #[test]
    fn desktop_without_battery_is_ac_whatever_the_line_says() {
        assert_eq!(classify_windows_power(255, 128), PowerSource::Ac);
        assert_eq!(classify_windows_power(0, 128), PowerSource::Ac);
    }

    #[test]
    fn laptop_line_status_maps_directly() {
        // 8 = charging, 1 = high: a battery is present.
        assert_eq!(classify_windows_power(1, 8), PowerSource::Ac);
        assert_eq!(classify_windows_power(0, 1), PowerSource::Battery);
    }

    // The real OS read (or the `Unknown` fallback) never panics.
    #[test]
    fn system_power_reads_without_panicking() {
        use super::super::PowerStatus;
        let _ = SystemPower.current();
    }
}
