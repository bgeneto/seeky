//! The energy and battery policy, hardware-free (SPEC-0007-R2, R5, §5.1,
//! §5.8; WP-8.5).
//!
//! The policy is a pure function, so these tests drive it through power
//! traces: AC to battery, battery to AC, full speed across an unplug, and the
//! `pause_semantic` behaviour. The governor's wiring of the same decision
//! (events, lane pauses, the poll interval) is covered by the unit tests
//! beside `indexing/governor.rs`.

use proptest::prelude::*;
use seeky_core::{BatteryBehavior, GovernorMode, PowerSource};
use seeky_engine::indexing::{
    EnergyDecision, POWER_POLL_INTERVAL_MS, PowerPoll, classify_windows_power, decide_energy,
};

/// Replay a power trace from `start` and return each step's decision, the way
/// the governor applies them: the decided mode and the observed power carry
/// over to the next step.
fn replay(
    start_mode: GovernorMode,
    start_power: PowerSource,
    behavior: BatteryBehavior,
    trace: &[PowerSource],
) -> Vec<EnergyDecision> {
    let mut mode = start_mode;
    let mut previous = start_power;
    trace
        .iter()
        .map(|&observed| {
            let decision = decide_energy(mode, previous, observed, behavior);
            mode = decision.mode;
            previous = observed;
            decision
        })
        .collect()
}

// SPEC-0007-R2, §5.8: in default, unplugging under `pause_semantic` pauses the
// semantic lane and does not change the mode.
#[test]
fn ac_to_battery_in_default_pauses_semantic_only_under_pause_semantic() {
    let pause = decide_energy(
        GovernorMode::Default,
        PowerSource::Ac,
        PowerSource::Battery,
        BatteryBehavior::PauseSemantic,
    );
    assert_eq!(
        pause,
        EnergyDecision {
            mode: GovernorMode::Default,
            power_lost: false,
            pause_semantic: true,
        }
    );
    let prefer = decide_energy(
        GovernorMode::Default,
        PowerSource::Ac,
        PowerSource::Battery,
        BatteryBehavior::PreferEfficient,
    );
    assert!(!prefer.pause_semantic, "prefer_efficient never pauses");
    assert!(!prefer.power_lost);
    assert_eq!(prefer.mode, GovernorMode::Default);
}

// SPEC-0007 §5.8: back on AC, the battery pause is released.
#[test]
fn resume_on_ac_releases_the_battery_pause() {
    let decisions = replay(
        GovernorMode::Default,
        PowerSource::Ac,
        BatteryBehavior::PauseSemantic,
        &[PowerSource::Battery, PowerSource::Battery, PowerSource::Ac],
    );
    let paused: Vec<bool> = decisions.iter().map(|d| d.pause_semantic).collect();
    assert_eq!(paused, [true, true, false]);
    assert!(decisions.iter().all(|d| d.mode == GovernorMode::Default));
}

// SPEC-0007-R5: AC loss during full speed returns to default with
// `power_lost`, exactly once.
#[test]
fn full_speed_downgrades_on_ac_loss() {
    let decisions = replay(
        GovernorMode::FullSpeed,
        PowerSource::Ac,
        BatteryBehavior::PreferEfficient,
        &[PowerSource::Ac, PowerSource::Battery, PowerSource::Battery],
    );
    assert_eq!(decisions[0].mode, GovernorMode::FullSpeed);
    assert!(decisions[1].power_lost);
    assert_eq!(decisions[1].mode, GovernorMode::Default);
    assert!(!decisions[2].power_lost, "the downgrade is reported once");
    assert_eq!(decisions[2].mode, GovernorMode::Default);
}

// SPEC-0007-R5, §5.8: after the downgrade, `pause_semantic` applies at once.
#[test]
fn full_speed_downgrade_applies_the_battery_policy() {
    let decision = decide_energy(
        GovernorMode::FullSpeed,
        PowerSource::Ac,
        PowerSource::Battery,
        BatteryBehavior::PauseSemantic,
    );
    assert!(decision.power_lost);
    assert_eq!(decision.mode, GovernorMode::Default);
    assert!(decision.pause_semantic);
}

// SPEC-0007 §5.1: full speed started on battery is not ended by staying on
// battery, and `pause_semantic` does not apply in full speed (ADR-0025 item 4).
#[test]
fn full_speed_started_on_battery_keeps_running() {
    let decisions = replay(
        GovernorMode::FullSpeed,
        PowerSource::Battery,
        BatteryBehavior::PauseSemantic,
        &[PowerSource::Battery, PowerSource::Battery],
    );
    for decision in decisions {
        assert_eq!(decision.mode, GovernorMode::FullSpeed);
        assert!(!decision.power_lost);
        assert!(!decision.pause_semantic);
    }
}

// SPEC-0007 §5.8: an unknown source behaves as AC and never pauses.
#[test]
fn unknown_power_behaves_as_ac() {
    for mode in GovernorMode::ALL {
        let decision = decide_energy(
            mode,
            PowerSource::Ac,
            PowerSource::Unknown,
            BatteryBehavior::PauseSemantic,
        );
        assert_eq!(decision.mode, mode);
        assert!(!decision.power_lost);
        assert!(!decision.pause_semantic);
    }
    // Unknown to battery is an AC loss: unknown counted as AC.
    let decision = decide_energy(
        GovernorMode::FullSpeed,
        PowerSource::Unknown,
        PowerSource::Battery,
        BatteryBehavior::PreferEfficient,
    );
    assert!(decision.power_lost);
}

// SPEC-0007 §5.1: `paused` stays paused through any power change; the user's
// pause is already stopping every lane.
#[test]
fn paused_is_never_changed_by_power() {
    let decisions = replay(
        GovernorMode::Paused,
        PowerSource::Ac,
        BatteryBehavior::PauseSemantic,
        &[PowerSource::Battery, PowerSource::Ac, PowerSource::Unknown],
    );
    for decision in decisions {
        assert_eq!(decision.mode, GovernorMode::Paused);
        assert!(!decision.power_lost);
        assert!(!decision.pause_semantic);
    }
}

// WP-8.5: Windows `SYSTEM_POWER_STATUS` maps to a power source without
// hardware; a desktop with no battery is AC, an unreadable state is unknown.
#[test]
fn windows_power_status_classification() {
    assert_eq!(classify_windows_power(1, 8), PowerSource::Ac);
    assert_eq!(classify_windows_power(0, 2), PowerSource::Battery);
    assert_eq!(classify_windows_power(255, 128), PowerSource::Ac);
    assert_eq!(classify_windows_power(255, 255), PowerSource::Unknown);
    assert_eq!(classify_windows_power(255, 1), PowerSource::Unknown);
}

// WP-8.5: the poll is due once per interval and survives a clock going back.
#[test]
fn power_poll_is_rate_limited_and_survives_clock_jumps() {
    let poll = PowerPoll::default();
    assert!(poll.due(5_000));
    assert!(!poll.due(5_000 + POWER_POLL_INTERVAL_MS - 1));
    assert!(poll.due(5_000 + POWER_POLL_INTERVAL_MS));
    assert!(
        poll.due(1_000),
        "a clock that moves back makes the poll due"
    );
    assert!(!poll.due(1_001));
}

fn power() -> impl Strategy<Value = PowerSource> {
    prop_oneof![
        Just(PowerSource::Ac),
        Just(PowerSource::Battery),
        Just(PowerSource::Unknown),
    ]
}

fn mode() -> impl Strategy<Value = GovernorMode> {
    prop_oneof![
        Just(GovernorMode::Default),
        Just(GovernorMode::FullSpeed),
        Just(GovernorMode::Paused),
    ]
}

fn behavior() -> impl Strategy<Value = BatteryBehavior> {
    prop_oneof![
        Just(BatteryBehavior::PreferEfficient),
        Just(BatteryBehavior::PauseSemantic),
    ]
}

proptest! {
    // WP-8.5: the policy is deterministic; the same trace gives the same
    // decisions.
    #[test]
    fn energy_policy_is_deterministic(
        start in mode(),
        first in power(),
        behavior in behavior(),
        trace in proptest::collection::vec(power(), 0..32),
    ) {
        prop_assert_eq!(
            replay(start, first, behavior, &trace),
            replay(start, first, behavior, &trace)
        );
    }

    // SPEC-0007-R5, R7, §5.8 invariants over any trace: power never starts
    // full speed or pauses/unpauses the governor; full speed ends only on an
    // AC-to-battery transition; the semantic pause needs default, battery,
    // and `pause_semantic`.
    #[test]
    fn energy_policy_invariants_hold_over_any_trace(
        start in mode(),
        first in power(),
        behavior in behavior(),
        trace in proptest::collection::vec(power(), 1..32),
    ) {
        let mut mode = start;
        let mut previous = first;
        for observed in trace {
            let decision = decide_energy(mode, previous, observed, behavior);
            match mode {
                GovernorMode::Paused => prop_assert_eq!(decision.mode, GovernorMode::Paused),
                GovernorMode::Default => prop_assert_eq!(decision.mode, GovernorMode::Default),
                GovernorMode::FullSpeed => {
                    let lost = observed == PowerSource::Battery && previous != PowerSource::Battery;
                    prop_assert_eq!(decision.power_lost, lost);
                    let expected = if lost { GovernorMode::Default } else { GovernorMode::FullSpeed };
                    prop_assert_eq!(decision.mode, expected);
                }
            }
            prop_assert!(!decision.power_lost || mode == GovernorMode::FullSpeed);
            prop_assert_eq!(
                decision.pause_semantic,
                decision.mode == GovernorMode::Default
                    && observed == PowerSource::Battery
                    && behavior == BatteryBehavior::PauseSemantic
            );
            mode = decision.mode;
            previous = observed;
        }
    }
}
