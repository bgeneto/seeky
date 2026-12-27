//! The indexing governor: modes, ceilings, and the constraint hint the lanes
//! and `seeky-infer` receive (SPEC-0007 §4.3, §5.1, §5.8, R1-R8, R31-R34).
//!
//! The governor only decides *constraints*. It never names a provider, never
//! changes the active model, never starts a download, and never starts a
//! reindex (SPEC-0007-R7, ADR-0025): a mode change produces a typed event and a
//! [`seeky_core::GovernorHint`], nothing else.

use super::core_share::{CoreSamples, CoreShare};
use super::energy::{PowerPoll, decide_energy};
use super::{Clock, Control, EventBus, IndexerError};
use seeky_core::{
    CoreChoice, CpuTopology, GovernorCeilings, GovernorHint, GovernorMode, GovernorStatus,
    IndexerEvent, Lane, LaneStatus, ModeChangeReason, PauseReason, PowerSource, Processor,
    ThreadPlacement, ThreadPlacer, thread_plan,
};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// The machine's power source; a trait so tests inject AC, battery, or unknown
/// (SPEC-0007 §5.8).
pub trait PowerStatus: Send + Sync {
    /// The source observed now.
    fn current(&self) -> PowerSource;
}

/// Snapshot of process resident bytes and host physical memory (ADR-0071,
/// SPEC-0007-R31). Zero means "unknown" for any field.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MemorySnapshot {
    /// Bytes the process currently has resident (`WorkingSetSize` on Windows,
    /// `VmRSS` on Linux); `0` means unknown.
    pub process_used_bytes: u64,
    /// Total installed physical RAM on the host; `0` means unknown.
    pub host_total_bytes: u64,
    /// Currently available physical RAM on the host; `0` means unknown.
    pub host_available_bytes: u64,
}

/// Process memory in bytes, read through a trait so tests fake it
/// (SPEC-0007-R31, Q4).
pub trait MemoryGauge: Send + Sync {
    /// Bytes the process currently has resident; `0` means "unknown".
    fn used_bytes(&self) -> u64;

    /// Process resident bytes plus host total/available physical RAM (ADR-0071).
    fn snapshot(&self) -> MemorySnapshot {
        MemorySnapshot {
            process_used_bytes: self.used_bytes(),
            host_total_bytes: 0,
            host_available_bytes: 0,
        }
    }
}

/// A platform without a memory gauge reports `0`, which never pauses.
#[derive(Debug, Default)]
pub struct UnknownMemory;

impl MemoryGauge for UnknownMemory {
    fn used_bytes(&self) -> u64 {
        0
    }
}

/// Above this share of the dynamic ceiling the indexing caps are halved (ADR-0064 / ADR-0071).
const MEMORY_SOFT_PERCENT: u8 = 80;
/// The latch clears only after a loaded window completes at or below this share.
const MEMORY_RELAX_PERCENT: u8 = 70;
/// The cap scale while the soft band or the latch is active.
const MEMORY_PRESSURE_SCALE_PERCENT: u8 = 50;
/// Initial cooldown (ms) after all 3 relief stages fail to recover before
/// granting a crawl micro-window (ADR-0071, SPEC-0007-R55).
pub(crate) const INITIAL_PRESSURE_COOLDOWN_MS: i64 = 5_000;
/// Maximum exponential-backoff cooldown (ms) between crawl windows (ADR-0071).
pub(crate) const MAX_PRESSURE_COOLDOWN_MS: i64 = 30_000;
/// Passage cap for a single crawl-mode micro-window (ADR-0071, SPEC-0007-R55).
pub(crate) const CRAWL_MAX_BATCH_SIZE: usize = 4;
/// Token cap for a single crawl-mode micro-window (ADR-0071, SPEC-0007-R55).
pub(crate) const CRAWL_MAX_BATCH_TOKENS: usize = 1_024;

/// Next action for a lane parked under `MemoryPressure` (ADR-0071, SPEC-0007-R50/R55).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MemoryPressureAction {
    /// Lane is no longer paused for memory pressure.
    NotPaused,
    /// Run this escalating relief stage and re-sample memory immediately.
    Relieve(super::PressureReliefStage),
    /// All applicable relief stages ran; wait for the bounded cooldown or early recovery.
    WaitCooldown,
    /// Memory recovered below thresholds; pause cleared cleanly.
    ResumeRecovered,
    /// Bounded cooldown expired; pause cleared for one crawl-mode micro-window.
    ResumeCrawl,
}

/// Active pause reasons for one lane; multiple independent ceilings (disk,
/// memory, battery, user) can pause the same lane without clobbering each other.
#[derive(Clone, Debug, Default)]
struct PauseReasonSet {
    reasons: Vec<PauseReason>,
}

impl PauseReasonSet {
    fn insert(&mut self, reason: PauseReason) -> bool {
        if self.reasons.contains(&reason) {
            return false;
        }
        self.reasons.push(reason);
        true
    }

    fn remove(&mut self, reason: PauseReason) -> bool {
        let before = self.reasons.len();
        self.reasons.retain(|r| *r != reason);
        self.reasons.len() != before
    }

    fn clear(&mut self) {
        self.reasons.clear();
    }

    fn contains(&self, reason: PauseReason) -> bool {
        self.reasons.contains(&reason)
    }

    fn primary(&self) -> Option<PauseReason> {
        // Deterministic priority: user > disk > a stop or check of the store >
        // memory > battery > anything else.
        for candidate in [
            PauseReason::UserPaused,
            PauseReason::DiskFull,
            PauseReason::WritesPaused,
            PauseReason::Verifying,
            PauseReason::MemoryPressure,
            PauseReason::BatteryPolicy,
        ] {
            if self.reasons.contains(&candidate) {
                return Some(candidate);
            }
        }
        self.reasons.first().copied()
    }
}

/// State behind the governor.
struct GovernorState {
    status: GovernorStatus,
    /// User pause persisted across sessions (SPEC-0007-R1, Q5).
    paused_by_user: bool,
    /// Per-lane pause reasons installed by the ceilings (memory, battery, disk).
    lane_pauses: [PauseReasonSet; 3],
    /// The last non-zero process gauge reading, for the soft band (ADR-0064 / ADR-0071).
    last_used_bytes: u64,
    /// Last observed host total physical RAM (`0` = unknown, ADR-0071).
    last_host_total_bytes: u64,
    /// Last observed host available physical RAM (`0` = unknown, ADR-0071).
    last_host_available_bytes: u64,
    /// Set by a `MemoryPressure` pause; cleared only by a loaded window at or
    /// below the relax threshold.
    pressure_scale_latched: bool,
    /// Next escalating relief stage to run while `MemoryPressure` is active.
    next_relief_stage: Option<super::PressureReliefStage>,
    /// Clock timestamp (ms) when the current `MemoryPressure` episode entered.
    pressure_entered_at_ms: i64,
    /// Current exponential-backoff cooldown duration (ms) for crawl mode.
    pressure_cooldown_ms: i64,
    /// Clock deadline (ms) at which the next crawl window is granted.
    pressure_cooldown_until_ms: Option<i64>,
    /// True while one crawl-mode micro-window has been granted (ADR-0071).
    crawl_window_active: bool,
    /// Where the lanes ran in the default mode (SPEC-0007-R78).
    cores: CoreShare,
}

/// The processor that runs the indexing: what it is made of, and how a thread
/// asks for a place on it.
#[derive(Clone)]
pub struct HostCpu {
    pub topology: CpuTopology,
    pub placer: Arc<dyn ThreadPlacer>,
}

impl HostCpu {
    /// A processor of this make-up whose threads ask for nothing.
    #[must_use]
    pub fn without_placing(topology: CpuTopology) -> Self {
        Self {
            topology,
            placer: Arc::new(NoPlacer),
        }
    }

    /// Only the number of logical processors is known: what a governor has that
    /// was told nothing.
    #[cfg(test)]
    fn unknown() -> Self {
        let logical = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        Self::without_placing(CpuTopology::unknown(logical))
    }
}

struct NoPlacer;

impl ThreadPlacer for NoPlacer {
    fn place(&self, _placement: ThreadPlacement) -> bool {
        false
    }

    fn current_core(&self) -> Option<CoreChoice> {
        None
    }
}

/// The calling thread runs at normal speed while this lives.
#[must_use]
pub(crate) struct NormalSpeed<'a> {
    governor: &'a Governor,
    before: ThreadPlacement,
}

impl Drop for NormalSpeed<'_> {
    fn drop(&mut self) {
        // A thread that had no place, such as one of a user, gets none.
        if self.before != ThreadPlacement::default() {
            self.governor.place_this_thread();
        }
    }
}

/// Runs when full speed began or ended, a pause ended, the power source
/// changed, or the cores are to be named: the sessions of the indexing may
/// belong elsewhere now (SPEC-0007-R78, SPEC-0012-R9, R55, R56). It may run on a
/// lane thread, so it returns at once.
pub(crate) type ModeChangeHook = Arc<dyn Fn() + Send + Sync>;

/// The governor.
pub struct Governor {
    state: RwLock<GovernorState>,
    power: Arc<dyn PowerStatus>,
    events: Arc<EventBus>,
    control: Control,
    clock: Arc<dyn Clock>,
    /// Rate limit for the lanes' power reads (WP-8.5).
    power_poll: PowerPoll,
    cpu: HostCpu,
    mode_change_hook: Mutex<Option<ModeChangeHook>>,
    /// How often a change of the mode ran the hook.
    mode_change_rebuilds: AtomicU64,
    /// Published changes so far. Work that keeps a session over many windows or
    /// pages compares it, to know when to ask for the session again.
    changes: AtomicU64,
}

impl Governor {
    /// A governor for one session.
    ///
    /// `start_paused` is the persisted user setting: every session starts in
    /// `default` or `paused`, never in `full_speed` (SPEC-0007-R1, R4).
    #[cfg(test)]
    pub(crate) fn new(
        ceilings: GovernorCeilings,
        power: Arc<dyn PowerStatus>,
        events: Arc<EventBus>,
        control: Control,
        clock: Arc<dyn Clock>,
        start_paused: bool,
    ) -> Arc<Self> {
        let cpu = HostCpu::unknown();
        Self::with_cpu(ceilings, power, events, control, clock, start_paused, cpu)
    }

    /// A governor on a described processor, as the engine opens it.
    pub(crate) fn with_cpu(
        ceilings: GovernorCeilings,
        power: Arc<dyn PowerStatus>,
        events: Arc<EventBus>,
        control: Control,
        clock: Arc<dyn Clock>,
        start_paused: bool,
        cpu: HostCpu,
    ) -> Arc<Self> {
        let observed = power.current();
        let mode = if start_paused {
            GovernorMode::Paused
        } else {
            GovernorMode::Default
        };
        let status = GovernorStatus {
            mode,
            reason: ModeChangeReason::Restart,
            power: observed,
            ceilings,
            allow_discrete_gpu: false,
        };
        Arc::new(Self {
            state: RwLock::new(GovernorState {
                status,
                paused_by_user: start_paused,
                lane_pauses: std::array::from_fn(|_| PauseReasonSet::default()),
                last_used_bytes: 0,
                last_host_total_bytes: 0,
                last_host_available_bytes: 0,
                pressure_scale_latched: false,
                next_relief_stage: None,
                pressure_entered_at_ms: 0,
                pressure_cooldown_ms: INITIAL_PRESSURE_COOLDOWN_MS,
                pressure_cooldown_until_ms: None,
                crawl_window_active: false,
                cores: CoreShare::default(),
            }),
            power,
            events,
            control,
            clock,
            power_poll: PowerPoll::default(),
            cpu,
            mode_change_hook: Mutex::new(None),
            mode_change_rebuilds: AtomicU64::new(0),
            changes: AtomicU64::new(0),
        })
    }

    pub(crate) fn set_mode_change_hook(&self, hook: ModeChangeHook) {
        if let Ok(mut slot) = self.mode_change_hook.lock() {
            *slot = Some(hook);
        }
    }

    pub(crate) fn mode_change_rebuilds(&self) -> u64 {
        self.mode_change_rebuilds.load(Ordering::SeqCst)
    }

    /// How many changes were published: of the mode, of the power source, and
    /// those that [`Self::announce_change`] tells.
    pub(crate) fn changes(&self) -> u64 {
        self.changes.load(Ordering::SeqCst)
    }

    /// A setting moved a session of the indexing: work that keeps one over many
    /// windows or pages asks for it again (SPEC-0012-R56).
    pub(crate) fn announce_change(&self) {
        self.changes.fetch_add(1, Ordering::SeqCst);
        self.control.wake();
    }

    /// Where the threads of the indexing belong in the mode in force.
    #[must_use]
    pub fn placement(&self) -> ThreadPlacement {
        self.state.read().map_or_else(
            |_| self.placement_in(GovernorMode::Default, false),
            |state| self.placement_in(state.status.mode, state.cores.cpu_sets()),
        )
    }

    /// The place of the thread plan of `mode`. `cpu_sets` is what the lanes
    /// found in the default mode, and holds for that mode only (SPEC-0007-R78).
    fn placement_in(&self, mode: GovernorMode, cpu_sets: bool) -> ThreadPlacement {
        let mut placement = thread_plan(&self.cpu.topology, mode, Processor::Cpu).placement;
        placement.cpu_sets |= cpu_sets && mode == GovernorMode::Default;
        placement
    }

    /// A lane notes on which kind of core it ran, after each batch, page, or file
    /// (SPEC-0007-R78). Only the default mode on a processor with two kinds of
    /// cores asks the system.
    pub(crate) fn note_core(&self, lane: Lane) {
        if !self.cpu.topology.is_hybrid() || self.mode() != GovernorMode::Default {
            return;
        }
        let Some(core) = self.cpu.placer.current_core() else {
            return;
        };
        let too_few = {
            let Ok(mut state) = self.state.write() else {
                return;
            };
            if state.status.mode != GovernorMode::Default {
                return;
            }
            state.cores.add(lane, core == CoreChoice::Efficient)
        };
        if let Some(percent) = too_few {
            crate::diagnostics::cpu_sets_named(percent);
            // As after a change of mode: sessions that exist are built again.
            self.run_mode_change_hook();
            self.announce_change();
        }
    }

    /// The samples of each lane since the engine started: fast, semantic, visual.
    pub(crate) fn core_samples(&self) -> [CoreSamples; 3] {
        self.state
            .read()
            .map(|state| state.cores.lanes())
            .unwrap_or_default()
    }

    /// The share of the work on efficient cores since the default mode began, in
    /// percent; `None` in another mode or without a sample (SPEC-0007-R78).
    pub(crate) fn efficient_core_share_percent(&self) -> Option<u8> {
        let state = self.state.read().ok()?;
        (state.status.mode == GovernorMode::Default)
            .then(|| state.cores.mode_percent())
            .flatten()
    }

    fn mode(&self) -> GovernorMode {
        self.state
            .read()
            .map_or(GovernorMode::Default, |state| state.status.mode)
    }

    /// Asks the system to run the calling thread where the indexing belongs
    /// (SPEC-0007-R77). The system only hears from a thread when that place is
    /// another one than it asked for last, so work may call this often.
    pub fn place_this_thread(&self) {
        self.ask_for(self.placement());
    }

    /// For a step of an indexing thread that a search may wait for. The thread
    /// takes its place again when the guard is dropped, also after a panic.
    pub(crate) fn at_normal_speed(&self) -> NormalSpeed<'_> {
        NormalSpeed {
            governor: self,
            before: self.ask_for(ThreadPlacement::default()),
        }
    }

    /// Returns what this thread asked for before.
    fn ask_for(&self, placement: ThreadPlacement) -> ThreadPlacement {
        thread_local! {
            /// What this thread asked the system for last.
            static ASKED: Cell<ThreadPlacement> = Cell::new(ThreadPlacement::default());
        }
        let before = ASKED.replace(placement);
        if before != placement {
            // A refused wish is no error: the work runs on any core.
            self.cpu.placer.place(placement);
        }
        before
    }

    /// The current state.
    #[must_use]
    pub fn status(&self) -> GovernorStatus {
        self.state
            .read()
            .map(|state| state.status.clone())
            .unwrap_or_default()
    }

    /// The control surface shared with the lanes.
    pub(crate) fn control(&self) -> &Control {
        &self.control
    }

    /// The constraint set the lanes and `seeky-infer` receive (SPEC-0007-R2/R3).
    /// This is the only place that builds one for the engine.
    #[must_use]
    pub fn hint(&self) -> GovernorHint {
        let topology = &self.cpu.topology;
        let (mut hint, crawl, cpu_sets) = self
            .state
            .read()
            .map(|state| {
                (
                    state.status.hint(topology),
                    state.crawl_window_active,
                    // As in `placement_in`: what the lanes found holds for the
                    // default mode only.
                    state.cores.cpu_sets() && state.status.mode == GovernorMode::Default,
                )
            })
            .unwrap_or_else(|_| (GovernorStatus::default().hint(topology), false, false));
        hint.indexing_placement.cpu_sets |= cpu_sets;
        if crawl {
            hint.indexing_max_batch_size = hint.indexing_max_batch_size.min(CRAWL_MAX_BATCH_SIZE);
            hint.indexing_max_batch_tokens =
                hint.indexing_max_batch_tokens.min(CRAWL_MAX_BATCH_TOKENS);
        }
        hint
    }

    /// Whether the user paused indexing in this or a previous session.
    #[must_use]
    pub fn paused_by_user(&self) -> bool {
        self.state
            .read()
            .map(|state| state.paused_by_user)
            .unwrap_or(false)
    }

    /// Set a mode; an unsupported mode is rejected (SPEC-0007 §5.1).
    ///
    /// # Errors
    ///
    /// [`IndexerError::ModeRejected`] for a mode this build does not support.
    pub fn set_mode(&self, mode: GovernorMode) -> Result<GovernorStatus, IndexerError> {
        if !GovernorMode::ALL.contains(&mode) {
            return Err(IndexerError::ModeRejected);
        }
        let observed = self.power.current();
        let (previous, lanes_changed) = {
            let mut state = self.state_write()?;
            if state.status.mode == mode {
                // Cheap and idempotent: no event for a no-op (SPEC-0007 §5.1).
                return Ok(state.status.clone());
            }
            let previous = state.status.mode;
            state.status.mode = mode;
            state.status.reason = ModeChangeReason::User;
            state.paused_by_user = mode == GovernorMode::Paused;
            // A user choice is never an AC-loss transition: full speed may
            // start on battery (§5.1). Only the lane pause follows the mode.
            (previous, apply_energy(&mut state, observed, observed))
        };
        let status = self.publish(previous, mode, false);
        if lanes_changed {
            self.emit_lane_pauses();
        }
        Ok(status)
    }

    /// Both backlogs drained: full speed ends (SPEC-0007-R4).
    pub fn on_backlogs_drained(&self) -> bool {
        let (mode, lanes_changed) = {
            let Ok(mut state) = self.state.write() else {
                return false;
            };
            if state.status.mode != GovernorMode::FullSpeed {
                return false;
            }
            state.status.mode = GovernorMode::Default;
            state.status.reason = ModeChangeReason::BacklogDrained;
            let power = state.status.power;
            let lanes_changed = apply_energy(&mut state, power, power);
            (state.status.mode, lanes_changed)
        };
        self.publish(GovernorMode::FullSpeed, mode, false);
        if lanes_changed {
            self.emit_lane_pauses();
        }
        true
    }

    /// Refresh the power source; AC loss ends full speed (SPEC-0007-R5).
    ///
    /// Only a transition to battery ends `full_speed`; the battery policy's
    /// semantic-lane pause follows the mode and the power source (§5.8), and a
    /// change to it emits typed lane events.
    pub fn refresh_power(&self) -> GovernorStatus {
        let observed = self.power.current();
        let (power_changed, mode_before, mode, lanes_changed) = {
            let Ok(mut state) = self.state.write() else {
                return self.status();
            };
            let previous = state.status.power;
            let mode_before = state.status.mode;
            let lanes_changed = apply_energy(&mut state, previous, observed);
            let mode = state.status.mode;
            (previous != observed, mode_before, mode, lanes_changed)
        };
        let status = if power_changed || mode != mode_before {
            self.publish(mode_before, mode, power_changed)
        } else {
            self.status()
        };
        if lanes_changed {
            self.emit_lane_pauses();
        }
        status
    }

    /// Refresh the power source when the poll interval has elapsed on the
    /// injected clock; the lanes call this once per loop (WP-8.5).
    ///
    /// Returns the refreshed status when a read happened.
    pub fn poll_power(&self) -> Option<GovernorStatus> {
        self.power_poll
            .due(self.clock.now_ms())
            .then(|| self.refresh_power())
    }

    /// Whether a change of the power source would change something now although
    /// no lane starts a job: full speed would end, or a paused lane would go on
    /// (SPEC-0007-R72).
    pub(crate) fn power_matters(&self) -> bool {
        self.state.read().is_ok_and(|state| {
            state.status.mode == GovernorMode::FullSpeed
                || state
                    .lane_pauses
                    .iter()
                    .any(|pauses| pauses.contains(PauseReason::BatteryPolicy))
        })
    }

    /// Install or clear a lane pause from the ceilings (memory, disk).
    pub fn set_lane_pause(&self, lane: Lane, reason: Option<PauseReason>) -> Option<PauseReason> {
        let Ok(mut state) = self.state.write() else {
            return None;
        };
        let slot = &mut state.lane_pauses[lane_index(lane)];
        let previous = slot.primary();
        match reason {
            Some(reason) => {
                slot.insert(reason);
            }
            None => slot.clear(),
        }
        previous
    }

    /// Add one pause reason to a lane without clobbering other active reasons,
    /// and emit if the lane's primary pause reason changed.
    pub fn add_lane_pause_and_emit(&self, lane: Lane, reason: PauseReason) -> Option<PauseReason> {
        let (previous, current) = {
            let Ok(mut state) = self.state.write() else {
                return None;
            };
            let slot = &mut state.lane_pauses[lane_index(lane)];
            let previous = slot.primary();
            slot.insert(reason);
            (previous, slot.primary())
        };
        if previous != current {
            self.emit_lane_pauses();
        }
        previous
    }

    /// Clear one specific pause reason from a lane, preserving any other active
    /// reasons (such as `BatteryPolicy` or `MemoryPressure`), and emit if the
    /// lane's primary pause reason changed.
    pub fn clear_lane_pause_and_emit(
        &self,
        lane: Lane,
        reason: PauseReason,
    ) -> Option<PauseReason> {
        let (previous, current) = {
            let Ok(mut state) = self.state.write() else {
                return None;
            };
            let slot = &mut state.lane_pauses[lane_index(lane)];
            let previous = slot.primary();
            slot.remove(reason);
            (previous, slot.primary())
        };
        if previous != current {
            self.emit_lane_pauses();
        }
        previous
    }

    /// Apply the memory ceiling with hysteresis (SPEC-0007-R31/R50).
    ///
    /// Delegates to [`Self::observe_memory_snapshot`] with unknown host RAM
    /// (falling back to the `1.75 GB` floor or explicit ceiling override).
    pub fn observe_memory(&self, used_bytes: u64) -> Option<(PauseReason, bool)> {
        self.observe_memory_snapshot(MemorySnapshot {
            process_used_bytes: used_bytes,
            host_total_bytes: 0,
            host_available_bytes: 0,
        })
    }

    /// Apply the dynamic host-RAM process ceiling and host available-RAM guard
    /// with hysteresis (ADR-0071, SPEC-0007-R31/R50/R55).
    ///
    /// Above the dynamic ceiling or below the host available-RAM reserve, the
    /// semantic and visual lanes pause while the fast lane and search keep
    /// running. Below the recovery thresholds they resume cleanly and reset
    /// crawl backoff.
    pub fn observe_memory_snapshot(&self, snap: MemorySnapshot) -> Option<(PauseReason, bool)> {
        let Ok(mut state) = self.state.write() else {
            return None;
        };
        if snap.host_total_bytes > 0 {
            state.last_host_total_bytes = snap.host_total_bytes;
        }
        if snap.host_available_bytes > 0 {
            state.last_host_available_bytes = snap.host_available_bytes;
        }
        if snap.process_used_bytes > 0 {
            state.last_used_bytes = snap.process_used_bytes;
        }
        if snap.process_used_bytes == 0 && snap.host_available_bytes == 0 {
            return None;
        }
        // Do not re-pause mid-crawl-window: the window finishes its single
        // micro-batch and re-evaluates in `note_indexing_window_completed_snapshot`.
        if state.crawl_window_active {
            return None;
        }
        let host_total = if snap.host_total_bytes > 0 {
            snap.host_total_bytes
        } else {
            state.last_host_total_bytes
        };
        let ceiling = state
            .status
            .ceilings
            .effective_memory_ceiling_for(host_total);
        let recovery = state.status.ceilings.memory_recovery_percent.min(100);
        if ceiling == 0 {
            return None;
        }
        let reserve = GovernorCeilings::host_available_reserve_bytes(host_total);
        let process_over = snap.process_used_bytes > ceiling;
        let host_low = snap.host_available_bytes > 0 && snap.host_available_bytes < reserve;
        let semantic = lane_index(Lane::Semantic);
        let visual = lane_index(Lane::Visual);
        if process_over || host_low {
            // Latch the reduced caps across the pause: dropping the indexing
            // session can pull RSS below the relax threshold before reload.
            state.pressure_scale_latched = true;
            let mut changed = false;
            for lane in [semantic, visual] {
                if state.lane_pauses[lane].insert(PauseReason::MemoryPressure) {
                    changed = true;
                }
            }
            if changed {
                state.next_relief_stage = Some(super::PressureReliefStage::IndexingAndStore);
                state.pressure_entered_at_ms = self.clock.now_ms();
                state.pressure_cooldown_until_ms = None;
                drop(state);
                self.emit_lane_pauses();
                return Some((PauseReason::MemoryPressure, true));
            }
            return None;
        }
        let recovery_threshold = ceiling.saturating_mul(u64::from(recovery)) / 100;
        let process_ok =
            snap.process_used_bytes == 0 || snap.process_used_bytes < recovery_threshold;
        let host_ok = snap.host_available_bytes == 0
            || snap.host_available_bytes >= reserve.saturating_mul(3) / 2;
        if process_ok && host_ok {
            let mut changed = false;
            for lane in [semantic, visual] {
                if state.lane_pauses[lane].remove(PauseReason::MemoryPressure) {
                    changed = true;
                }
            }
            if changed {
                state.next_relief_stage = None;
                state.pressure_cooldown_until_ms = None;
                state.pressure_cooldown_ms = INITIAL_PRESSURE_COOLDOWN_MS;
                state.crawl_window_active = false;
                drop(state);
                self.emit_lane_pauses();
                return Some((PauseReason::MemoryPressure, false));
            }
        }
        None
    }

    /// Drive escalating relief and bounded-cooldown crawl-mode liveness while a
    /// lane is parked for `MemoryPressure` (ADR-0071, SPEC-0007-R50/R55).
    pub(crate) fn memory_pressure_step(
        &self,
        snap: MemorySnapshot,
        query_active: bool,
    ) -> MemoryPressureAction {
        if let Some((PauseReason::MemoryPressure, false)) = self.observe_memory_snapshot(snap) {
            return MemoryPressureAction::ResumeRecovered;
        }
        let Ok(mut state) = self.state.write() else {
            return MemoryPressureAction::NotPaused;
        };
        let semantic = lane_index(Lane::Semantic);
        if !state.lane_pauses[semantic].contains(PauseReason::MemoryPressure) {
            return MemoryPressureAction::NotPaused;
        }
        let now = self.clock.now_ms();
        let cooldown = state.pressure_cooldown_ms;
        let deadline = state.pressure_entered_at_ms.saturating_add(cooldown);
        if let Some(stage) = state.next_relief_stage {
            if stage == super::PressureReliefStage::IdleEmbedderAndTrim && query_active {
                // Never drop an actively serving embedder; arm cooldown instead.
                state.next_relief_stage = None;
                state.pressure_cooldown_until_ms.get_or_insert(deadline);
                return MemoryPressureAction::WaitCooldown;
            }
            state.next_relief_stage = stage.next();
            if state.next_relief_stage.is_none() {
                state.pressure_cooldown_until_ms.get_or_insert(deadline);
            }
            return MemoryPressureAction::Relieve(stage);
        }
        let until = *state.pressure_cooldown_until_ms.get_or_insert(deadline);
        if now < until {
            return MemoryPressureAction::WaitCooldown;
        }
        // Cooldown expired: grant one crawl micro-window so indexing never
        // stalls forever (ADR-0071, SPEC-0007-R55).
        state.crawl_window_active = true;
        state.pressure_scale_latched = true;
        state.pressure_cooldown_until_ms = None;
        state.pressure_cooldown_ms = state
            .pressure_cooldown_ms
            .saturating_mul(2)
            .min(MAX_PRESSURE_COOLDOWN_MS);
        let visual = lane_index(Lane::Visual);
        state.lane_pauses[semantic].remove(PauseReason::MemoryPressure);
        state.lane_pauses[visual].remove(PauseReason::MemoryPressure);
        drop(state);
        self.emit_lane_pauses();
        MemoryPressureAction::ResumeCrawl
    }

    /// Whether a bounded-cooldown crawl micro-window is currently active.
    #[must_use]
    pub(crate) fn is_crawl_mode(&self) -> bool {
        self.state
            .read()
            .map(|state| state.crawl_window_active)
            .unwrap_or(false)
    }

    /// Whether indexing runs should request ORT arena shrinkage (soft pressure,
    /// pressure latch, or crawl mode — ADR-0071, SPEC-0005-R31).
    #[must_use]
    pub(crate) fn should_shrink_arena(&self) -> bool {
        self.is_crawl_mode() || self.indexing_batch_scale() < 100
    }

    /// The effective dynamic memory ceiling for the last observed host RAM.
    #[must_use]
    pub(crate) fn effective_memory_ceiling_bytes(&self) -> u64 {
        self.state
            .read()
            .map(|state| {
                state
                    .status
                    .ceilings
                    .effective_memory_ceiling_for(state.last_host_total_bytes)
            })
            .unwrap_or(GovernorCeilings::R3_BUDGET_BYTES)
    }

    /// The indexing batch-cap multiplier from the soft band and its latch
    /// (ADR-0064 / ADR-0071): 50 % above 80 % of the dynamic ceiling, under low
    /// host available RAM, after a pressure pause, or while latched; 100 %
    /// otherwise. Unknown memory (`0`) never scales.
    #[must_use]
    pub(crate) fn indexing_batch_scale(&self) -> u8 {
        let Ok(state) = self.state.read() else {
            return 100;
        };
        let ceiling = state
            .status
            .ceilings
            .effective_memory_ceiling_for(state.last_host_total_bytes);
        if ceiling == 0 {
            return 100;
        }
        if state.pressure_scale_latched || state.crawl_window_active {
            return MEMORY_PRESSURE_SCALE_PERCENT;
        }
        let reserve = GovernorCeilings::host_available_reserve_bytes(state.last_host_total_bytes);
        if state.last_host_available_bytes > 0 && state.last_host_available_bytes < reserve {
            return MEMORY_PRESSURE_SCALE_PERCENT;
        }
        let soft = ceiling.saturating_mul(u64::from(MEMORY_SOFT_PERCENT)) / 100;
        if state.last_used_bytes > soft {
            MEMORY_PRESSURE_SCALE_PERCENT
        } else {
            100
        }
    }

    /// Clear the latched scale only after an indexing window ran with the
    /// indexing session loaded and finished at or below the relax threshold.
    #[cfg(test)]
    pub(crate) fn note_indexing_window_completed(&self, used_bytes: u64) {
        let (host_total, host_avail) = self
            .state
            .read()
            .map(|s| (s.last_host_total_bytes, s.last_host_available_bytes))
            .unwrap_or((0, 0));
        self.note_indexing_window_completed_snapshot(MemorySnapshot {
            process_used_bytes: used_bytes,
            host_total_bytes: host_total,
            host_available_bytes: host_avail,
        });
    }

    /// Complete one indexing window with full process + host RAM snapshot
    /// (ADR-0071, SPEC-0007-R50/R55).
    pub(crate) fn note_indexing_window_completed_snapshot(&self, snap: MemorySnapshot) {
        let was_crawl = {
            let Ok(mut state) = self.state.write() else {
                return;
            };
            if snap.host_total_bytes > 0 {
                state.last_host_total_bytes = snap.host_total_bytes;
            }
            if snap.host_available_bytes > 0 {
                state.last_host_available_bytes = snap.host_available_bytes;
            }
            let was_crawl = state.crawl_window_active;
            state.crawl_window_active = false;
            let host_total = if snap.host_total_bytes > 0 {
                snap.host_total_bytes
            } else {
                state.last_host_total_bytes
            };
            let ceiling = state
                .status
                .ceilings
                .effective_memory_ceiling_for(host_total);
            let reserve = GovernorCeilings::host_available_reserve_bytes(host_total);
            let host_ok = snap.host_available_bytes == 0
                || snap.host_available_bytes >= reserve.saturating_mul(3) / 2;
            if ceiling > 0 && snap.process_used_bytes > 0 {
                state.last_used_bytes = snap.process_used_bytes;
                let relax = ceiling.saturating_mul(u64::from(MEMORY_RELAX_PERCENT)) / 100;
                if snap.process_used_bytes <= relax && host_ok {
                    state.pressure_scale_latched = false;
                    state.pressure_cooldown_ms = INITIAL_PRESSURE_COOLDOWN_MS;
                }
            }
            was_crawl
        };
        if was_crawl {
            // Re-evaluate immediately after the crawl window commits: if memory
            // is still over ceiling or host RAM is still low, re-enter
            // MemoryPressure at Stage 1 so the indexing session drops between
            // crawl windows.
            let _ = self.observe_memory_snapshot(snap);
        }
    }

    /// Install or clear a lane pause and emit the matching typed event.
    pub fn set_lane_pause_and_emit(
        &self,
        lane: Lane,
        reason: Option<PauseReason>,
    ) -> Option<PauseReason> {
        let (previous, current) = {
            let Ok(mut state) = self.state.write() else {
                return None;
            };
            let slot = &mut state.lane_pauses[lane_index(lane)];
            let previous = slot.primary();
            match reason {
                Some(reason) => {
                    slot.insert(reason);
                }
                None => slot.clear(),
            }
            (previous, slot.primary())
        };
        if previous != current {
            self.emit_lane_pauses();
        }
        previous
    }

    pub(super) fn emit_lane_pauses(&self) {
        self.control.wake();
        let reasons = self.lane_pauses();
        for lane in [Lane::Fast, Lane::Semantic, Lane::Visual] {
            match reasons[lane_index(lane)] {
                Some(reason) => self.events.emit(IndexerEvent::LanePaused { lane, reason }),
                None => self.events.emit(IndexerEvent::LaneResumed { lane }),
            }
        }
    }

    /// The pause reasons in force.
    #[must_use]
    pub fn lane_pauses(&self) -> [Option<PauseReason>; 3] {
        self.state
            .read()
            .map(|state| {
                [
                    state.lane_pauses[0].primary(),
                    state.lane_pauses[1].primary(),
                    state.lane_pauses[2].primary(),
                ]
            })
            .unwrap_or([None; 3])
    }

    /// Whether one specific reason is active on a lane, even when another
    /// higher-priority reason is the primary one. The memory relief must run
    /// whenever `MemoryPressure` is present (ADR-0064).
    #[must_use]
    pub(crate) fn lane_has_pause(&self, lane: Lane, reason: PauseReason) -> bool {
        self.state
            .read()
            .map(|state| state.lane_pauses[lane_index(lane)].contains(reason))
            .unwrap_or(false)
    }

    /// Mode plus the ceilings, for the status snapshot.
    #[must_use]
    pub fn ceilings(&self) -> GovernorCeilings {
        self.status().ceilings
    }

    /// Milliseconds now, through the injected clock.
    #[must_use]
    pub fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    /// Fill the per-lane pause reason for the status snapshot.
    pub(crate) fn lane_status(&self, lane: Lane, mut status: LaneStatus) -> LaneStatus {
        if let Ok(state) = self.state.read() {
            status.paused = state.lane_pauses[lane_index(lane)].primary();
            if status.paused.is_none() && state.status.mode == GovernorMode::Paused {
                status.paused = Some(PauseReason::UserPaused);
            }
        }
        status
    }

    fn state_write(&self) -> Result<std::sync::RwLockWriteGuard<'_, GovernorState>, IndexerError> {
        self.state.write().map_err(|_| IndexerError::ModeRejected)
    }

    /// Recompute the discrete-GPU constraint, emit the mode event, let the
    /// sessions follow, and wake the lanes. Called after every state change,
    /// without a lock of the governor held.
    fn publish(
        &self,
        previous: GovernorMode,
        mode: GovernorMode,
        power_changed: bool,
    ) -> GovernorStatus {
        self.follow_the_mode(previous);
        let status = self.status();
        self.emit_mode_changed(&status);
        // Full speed began or ended, a pause ended, or the computer was plugged
        // in or out. A pause changes no session: the lanes rest (SPEC-0012-R56).
        if (previous != mode || power_changed) && mode != GovernorMode::Paused {
            if previous != mode {
                self.mode_change_rebuilds.fetch_add(1, Ordering::SeqCst);
            }
            self.run_mode_change_hook();
        }
        // After the hook: a lane that sees the new count asks for its session
        // again, and then it must find what the hook asked for.
        self.changes.fetch_add(1, Ordering::SeqCst);
        self.control.wake();
        status
    }

    fn run_mode_change_hook(&self) {
        let hook = self
            .mode_change_hook
            .lock()
            .ok()
            .and_then(|slot| slot.clone());
        if let Some(hook) = hook {
            hook();
        }
    }

    /// What the mode in force means for the rest of the state.
    fn follow_the_mode(&self, previous: GovernorMode) {
        let Ok(mut state) = self.state.write() else {
            return;
        };
        // Only `full_speed` sets the flag (SPEC-0007-R2, R3). Without it the
        // provider layer decides by its own rule (SPEC-0012-R9).
        state.status.allow_discrete_gpu = state.status.mode == GovernorMode::FullSpeed;
        if previous != state.status.mode && state.status.mode == GovernorMode::Default {
            state.cores.start_mode();
        }
    }

    fn emit_mode_changed(&self, status: &GovernorStatus) {
        let event = IndexerEvent::ModeChanged {
            status: status.clone(),
            reason: status.reason,
        };
        self.events.emit(event);
        // SPEC-0017-R8: the change, in the local log.
        crate::diagnostics::governor_changed(status);
        tracing::info_span!(
            "index.governor",
            mode = status.mode.as_str(),
            reason = status.reason.as_str(),
            power = ?status.power
        )
        .in_scope(|| {});
    }
}

/// Apply one energy decision to the state (SPEC-0007-R5, §5.8).
///
/// Records `observed`, ends `full_speed` on an AC-loss transition, and sets or
/// clears the battery pause on the semantic lane without clobbering another
/// ceiling's reason. Returns whether a lane pause changed.
fn apply_energy(state: &mut GovernorState, previous: PowerSource, observed: PowerSource) -> bool {
    let decision = decide_energy(
        state.status.mode,
        previous,
        observed,
        state.status.ceilings.battery_behavior,
    );
    state.status.power = observed;
    if decision.power_lost {
        state.status.mode = decision.mode;
        state.status.reason = ModeChangeReason::PowerLost;
    }
    let semantic = lane_index(Lane::Semantic);
    let before = state.lane_pauses[semantic].primary();
    if decision.pause_semantic {
        state.lane_pauses[semantic].insert(PauseReason::BatteryPolicy);
    } else {
        state.lane_pauses[semantic].remove(PauseReason::BatteryPolicy);
    }
    state.lane_pauses[semantic].primary() != before
}

fn lane_index(lane: Lane) -> usize {
    match lane {
        Lane::Fast => 0,
        Lane::Semantic => 1,
        Lane::Visual => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::capture::{capture, named as events_named};
    use crate::indexing::{FakeClock, SystemClock};
    use seeky_core::{BatteryBehavior, LogicalCpu};

    struct FakePower(std::sync::Mutex<PowerSource>);

    impl PowerStatus for FakePower {
        fn current(&self) -> PowerSource {
            self.0
                .lock()
                .map(|power| *power)
                .unwrap_or(PowerSource::Unknown)
        }
    }

    fn build_governor(
        power: Arc<dyn PowerStatus>,
        start_paused: bool,
    ) -> (Arc<Governor>, Arc<EventBus>) {
        let events = Arc::new(EventBus::default());
        let governor = Governor::new(
            GovernorCeilings::default(),
            power,
            events.clone(),
            Control::new(),
            Arc::new(SystemClock),
            start_paused,
        );
        (governor, events)
    }

    fn ac() -> Arc<dyn PowerStatus> {
        Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)))
    }

    /// A placer that says what `answer` holds, and counts the questions.
    struct Cores {
        answer: Mutex<Option<CoreChoice>>,
        questions: AtomicU64,
    }

    impl ThreadPlacer for Cores {
        fn place(&self, _placement: ThreadPlacement) -> bool {
            true
        }

        fn current_core(&self) -> Option<CoreChoice> {
            self.questions.fetch_add(1, Ordering::SeqCst);
            *self.answer.lock().expect("answer")
        }
    }

    /// A governor on a made-up processor with one core of each class of `classes`.
    fn governor_on(classes: &[u8]) -> (Arc<Governor>, Arc<Cores>, Arc<AtomicU64>) {
        let cpus = (0..).zip(classes).map(|(number, &class)| LogicalCpu {
            id: u32::from(number),
            group: 0,
            number,
            core: u32::from(number),
            class,
        });
        let placer = Arc::new(Cores {
            answer: Mutex::new(Some(CoreChoice::Performance)),
            questions: AtomicU64::new(0),
        });
        let governor = Governor::with_cpu(
            GovernorCeilings::default(),
            ac(),
            Arc::new(EventBus::default()),
            Control::new(),
            Arc::new(SystemClock),
            false,
            HostCpu {
                topology: CpuTopology::new(cpus.collect()),
                placer: placer.clone(),
            },
        );
        let rebuilds = Arc::new(AtomicU64::new(0));
        let counted = rebuilds.clone();
        governor.set_mode_change_hook(Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        (governor, placer, rebuilds)
    }

    fn work(governor: &Governor, cores: &Cores, core: CoreChoice, samples: usize) {
        *cores.answer.lock().expect("answer") = Some(core);
        for _ in 0..samples {
            governor.note_core(Lane::Semantic);
        }
    }

    fn named(governor: &Governor) -> bool {
        let placement = governor.placement();
        assert_eq!(governor.hint().indexing_placement, placement);
        placement.cpu_sets
    }

    // SPEC-0007-R78: fewer than 80 % of the first 64 samples on efficient cores
    // name these cores, once, and the sessions are built again.
    #[test]
    fn work_on_the_wrong_cores_adds_cpu_sets_once() {
        let (governor, cores, rebuilds) = governor_on(&[1, 1, 0, 0]);
        let changes = governor.changes();
        let events = capture(|| {
            work(&governor, &cores, CoreChoice::Efficient, 51);
            work(&governor, &cores, CoreChoice::Performance, 12);
            assert!(!named(&governor), "63 samples decide nothing");
            work(&governor, &cores, CoreChoice::Performance, 200);
        });
        assert!(named(&governor));
        assert_eq!(governor.placement().cores, CoreChoice::Efficient);
        assert_eq!(rebuilds.load(Ordering::SeqCst), 1);
        assert_eq!(governor.changes(), changes + 1);
        assert_eq!(
            governor.mode_change_rebuilds(),
            0,
            "the mode did not change"
        );
        let logged = events_named(&events, "index.cpu_sets");
        assert_eq!(logged.len(), 1);
        assert_eq!(logged[0].get("efficient_cores"), Some("79"));

        // With 80 % or more the question is closed until the mode begins again.
        let (governor, cores, rebuilds) = governor_on(&[1, 1, 0, 0]);
        work(&governor, &cores, CoreChoice::Efficient, 52);
        work(&governor, &cores, CoreChoice::Performance, 200);
        assert!(!named(&governor));
        assert_eq!(rebuilds.load(Ordering::SeqCst), 0);
    }

    // SPEC-0007-R78: a processor with one kind of core is never asked.
    #[test]
    fn one_class_never_adds_cpu_sets() {
        for classes in [&[0_u8, 0, 0, 0][..], &[]] {
            let (governor, cores, rebuilds) = governor_on(classes);
            work(&governor, &cores, CoreChoice::Performance, 200);
            assert!(!named(&governor));
            assert_eq!(cores.questions.load(Ordering::SeqCst), 0);
            assert_eq!(rebuilds.load(Ordering::SeqCst), 0);
            assert_eq!(governor.efficient_core_share_percent(), None);
        }
    }

    // SPEC-0007-R78: the count begins again with each default mode, and full
    // speed and a pause ask the system nothing.
    #[test]
    fn a_new_default_mode_counts_the_cores_again() {
        let (governor, cores, _) = governor_on(&[1, 1, 0, 0]);
        let ends: [&dyn Fn(); 3] = [
            &|| {
                governor.set_mode(GovernorMode::Default).expect("default");
            },
            &|| {
                assert!(governor.on_backlogs_drained());
            },
            &|| {
                governor.set_mode(GovernorMode::Paused).expect("paused");
                governor.set_mode(GovernorMode::Default).expect("default");
            },
        ];
        for back_to_default in ends {
            work(&governor, &cores, CoreChoice::Performance, 64);
            assert!(named(&governor));
            assert_eq!(governor.efficient_core_share_percent(), Some(0));

            governor
                .set_mode(GovernorMode::FullSpeed)
                .expect("full speed");
            assert!(!named(&governor));
            let asked = cores.questions.load(Ordering::SeqCst);
            work(&governor, &cores, CoreChoice::Performance, 1);
            assert_eq!(cores.questions.load(Ordering::SeqCst), asked);
            assert_eq!(governor.efficient_core_share_percent(), None);

            back_to_default();
            assert!(!named(&governor));
            assert_eq!(governor.efficient_core_share_percent(), None);
            work(&governor, &cores, CoreChoice::Efficient, 1);
            assert_eq!(governor.efficient_core_share_percent(), Some(100));
            // Ends this default mode, so that the next turn begins its own.
            governor
                .set_mode(GovernorMode::FullSpeed)
                .expect("full speed");
            governor.set_mode(GovernorMode::Default).expect("default");
        }
    }

    // SPEC-0007-R78: an answer that the system does not give is no sample.
    #[test]
    fn a_core_of_no_known_kind_is_no_sample() {
        let (governor, cores, _) = governor_on(&[1, 0]);
        *cores.answer.lock().expect("answer") = None;
        for _ in 0..100 {
            governor.note_core(Lane::Fast);
        }
        assert_eq!(cores.questions.load(Ordering::SeqCst), 100);
        assert_eq!(governor.efficient_core_share_percent(), None);
        assert!(!named(&governor));
    }

    // SPEC-0007-R1: a session starts in default, or in paused when the user
    // paused indexing before the last shutdown.
    #[test]
    fn governor_starts_in_default_or_persisted_pause() {
        let (fresh, _) = build_governor(ac(), false);
        assert_eq!(fresh.status().mode, GovernorMode::Default);
        let (paused, _) = build_governor(ac(), true);
        assert_eq!(paused.status().mode, GovernorMode::Paused);
        assert_eq!(paused.status().reason, ModeChangeReason::Restart);
    }

    // SPEC-0007-R1/R4: full speed is never restored by a restart.
    #[test]
    fn full_speed_is_never_restored_after_restart() {
        let (first, _) = build_governor(ac(), false);
        first.set_mode(GovernorMode::FullSpeed).expect("full speed");
        assert_eq!(first.status().mode, GovernorMode::FullSpeed);
        // A new session with the same persisted setting starts in `default`.
        let (second, _) = build_governor(ac(), false);
        assert_eq!(second.status().mode, GovernorMode::Default);
        assert_eq!(second.status().reason, ModeChangeReason::Restart);
    }

    // SPEC-0007-R2, SPEC-0007-R3
    #[test]
    fn the_governor_allows_a_discrete_gpu_only_at_full_speed() {
        // Default, on mains power and on battery.
        for source in [PowerSource::Ac, PowerSource::Battery] {
            let power = FakePower(std::sync::Mutex::new(source));
            let (governor, _) = build_governor(Arc::new(power), false);
            assert_eq!(governor.status().mode, GovernorMode::Default);
            assert_eq!(governor.status().power, source);
            assert!(!governor.status().allow_discrete_gpu);
            assert!(!governor.hint().allow_discrete_gpu);
        }
        let (governor, _) = build_governor(ac(), false);
        let status = governor
            .set_mode(GovernorMode::FullSpeed)
            .expect("full speed");
        assert!(status.allow_discrete_gpu);
        assert!(governor.hint().allow_discrete_gpu);
        assert!(
            governor.hint().indexing_max_batch_size
                > GovernorHint::default().indexing_max_batch_size
        );
    }

    // SPEC-0007-R4: both backlogs drained ends full speed.
    #[test]
    fn full_speed_ends_when_backlog_drains() {
        let (governor, _) = build_governor(ac(), false);
        governor
            .set_mode(GovernorMode::FullSpeed)
            .expect("full speed");
        assert!(governor.on_backlogs_drained());
        assert_eq!(governor.status().mode, GovernorMode::Default);
        assert_eq!(governor.status().reason, ModeChangeReason::BacklogDrained);
        // A second drain is a no-op.
        assert!(!governor.on_backlogs_drained());
    }

    // SPEC-0007-R4: turning full speed off returns to default.
    #[test]
    fn full_speed_toggle_off_returns_default() {
        let (governor, _) = build_governor(ac(), false);
        governor
            .set_mode(GovernorMode::FullSpeed)
            .expect("full speed");
        let status = governor.set_mode(GovernorMode::Default).expect("default");
        assert_eq!(status.mode, GovernorMode::Default);
        assert_eq!(status.reason, ModeChangeReason::User);
        assert!(!status.allow_discrete_gpu);
    }

    // SPEC-0007-R4: a restart never restores full speed (see the R1 test); this
    // one states the persisted setting is a boolean, not a mode string.
    #[test]
    fn restart_never_restores_full_speed() {
        let (governor, _) = build_governor(ac(), false);
        governor
            .set_mode(GovernorMode::FullSpeed)
            .expect("full speed");
        governor.set_mode(GovernorMode::Paused).expect("paused");
        assert!(governor.paused_by_user());
        let (restarted, _) = build_governor(ac(), governor.paused_by_user());
        assert_eq!(restarted.status().mode, GovernorMode::Paused);
    }

    // SPEC-0007-R5: AC loss ends full speed with a typed reason.
    #[test]
    fn ac_loss_ends_full_speed() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let (governor, events) = build_governor(power.clone(), false);
        let receiver = events.subscribe();
        governor
            .set_mode(GovernorMode::FullSpeed)
            .expect("full speed");
        assert!(matches!(
            receiver.recv().expect("event"),
            IndexerEvent::ModeChanged {
                reason: ModeChangeReason::User,
                ..
            }
        ));
        *power.0.lock().expect("power") = PowerSource::Battery;
        let status = governor.refresh_power();
        assert_eq!(status.mode, GovernorMode::Default);
        assert_eq!(status.reason, ModeChangeReason::PowerLost);
        assert_eq!(status.power, PowerSource::Battery);
        assert!(matches!(
            receiver.recv().expect("event"),
            IndexerEvent::ModeChanged {
                status,
                reason: ModeChangeReason::PowerLost,
            } if status.power == PowerSource::Battery
        ));
        assert!(!status.allow_discrete_gpu);
    }

    // SPEC-0007-R8: mode events are typed and carry no strings to parse.
    #[test]
    fn mode_events_are_typed() {
        let (governor, events) = build_governor(ac(), false);
        let receiver = events.subscribe();
        let status = governor.set_mode(GovernorMode::Paused).expect("paused");
        match receiver.recv().expect("event") {
            IndexerEvent::ModeChanged { status, reason } => {
                assert_eq!(status.mode, GovernorMode::Paused);
                assert_eq!(reason, ModeChangeReason::User);
                assert_eq!(status.power, PowerSource::Ac);
            }
            other => panic!("unexpected event {other:?}"),
        }
        assert_eq!(status.mode, GovernorMode::Paused);
        // Setting the current mode is a no-op that emits nothing.
        governor.set_mode(GovernorMode::Paused).expect("idempotent");
        assert!(receiver.try_recv().is_err(), "no event for a no-op");
    }

    // SPEC-0007-R31: the memory ceiling pauses the semantic lane and never
    // search.
    #[test]
    fn memory_ceiling_pauses_semantic_lane_not_search() {
        let (governor, _) = build_governor(ac(), false);
        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        assert!(governor.observe_memory(ceiling + 1).is_some());
        let pauses = governor.lane_pauses();
        assert_eq!(pauses[0], None, "the fast lane and search keep running");
        assert_eq!(pauses[1], Some(PauseReason::MemoryPressure));
        assert_eq!(pauses[2], Some(PauseReason::MemoryPressure));
        // An unknown gauge never pauses.
        assert!(governor.observe_memory(0).is_none());
    }

    // SPEC-0007-R31: hysteresis resumes below the recovery threshold.
    #[test]
    fn semantic_lane_resumes_below_recovery_threshold() {
        let (governor, _) = build_governor(ac(), false);
        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        assert!(governor.observe_memory(ceiling + 1).is_some());
        // Between the threshold and the ceiling: still paused.
        assert!(governor.observe_memory(ceiling * 95 / 100).is_none());
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::MemoryPressure));
        // Below the 90 % threshold: resumed.
        assert!(governor.observe_memory(ceiling / 2).is_some());
        assert_eq!(governor.lane_pauses()[1], None);
    }

    // SPEC-0007-R50: the soft band halves the caps between 80 % and 100 %.
    #[test]
    fn memory_soft_band_scales_indexing_batches() {
        let (governor, _) = build_governor(ac(), false);
        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        assert_eq!(governor.indexing_batch_scale(), 100);
        governor.observe_memory(ceiling * 85 / 100);
        assert_eq!(governor.indexing_batch_scale(), 50);
        governor.observe_memory(ceiling * 50 / 100);
        assert_eq!(governor.indexing_batch_scale(), 100);
    }

    // SPEC-0007-R50: the latched scale restores only below the relax threshold.
    #[test]
    fn memory_scale_restores_below_the_relax_threshold() {
        let (governor, _) = build_governor(ac(), false);
        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        governor.observe_memory(ceiling + 1);
        governor.observe_memory(ceiling * 50 / 100);
        assert_eq!(governor.indexing_batch_scale(), 50);
        governor.note_indexing_window_completed(ceiling * 75 / 100);
        assert_eq!(
            governor.indexing_batch_scale(),
            50,
            "75 % is above the 70 % relax threshold"
        );
        governor.note_indexing_window_completed(ceiling * 65 / 100);
        assert_eq!(governor.indexing_batch_scale(), 100);
    }

    // SPEC-0007-R50: a pressure pause latches 50 % until a loaded window
    // completes below 70 %, so dropping the session cannot reset the caps.
    #[test]
    fn memory_pressure_latches_scale_until_loaded_window_completes_below_relax() {
        let (governor, _) = build_governor(ac(), false);
        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        assert!(governor.observe_memory(ceiling + 1).is_some());
        assert_eq!(governor.indexing_batch_scale(), 50);
        // The release drops RSS well below the relax threshold; the pause
        // clears but the cap latch must remain until a loaded window runs.
        assert!(governor.observe_memory(ceiling * 40 / 100).is_some());
        assert_eq!(governor.lane_pauses()[1], None);
        assert_eq!(governor.indexing_batch_scale(), 50);
        governor.note_indexing_window_completed(ceiling * 65 / 100);
        assert_eq!(governor.indexing_batch_scale(), 100);
    }

    // SPEC-0007-R50: an unknown gauge never scales or latches.
    #[test]
    fn unknown_memory_never_scales() {
        let (governor, _) = build_governor(ac(), false);
        assert!(governor.observe_memory(0).is_none());
        assert_eq!(governor.indexing_batch_scale(), 100);
        governor.note_indexing_window_completed(0);
        assert_eq!(governor.indexing_batch_scale(), 100);
    }

    // SPEC-0007-R50: the fast lane and search are never paused for memory.
    #[test]
    fn memory_pressure_keeps_the_fast_lane_running() {
        let (governor, _) = build_governor(ac(), false);
        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        governor.observe_memory(ceiling + 1);
        assert_eq!(governor.lane_pauses()[0], None);
        assert_ne!(governor.status().mode, GovernorMode::Paused);
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::MemoryPressure));
    }

    // SPEC-0007-R50: the relief condition is the active MemoryPressure reason,
    // not only the highest-priority one.
    #[test]
    fn memory_pressure_is_active_when_user_pause_is_primary() {
        let (governor, _) = build_governor(ac(), false);
        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        governor.add_lane_pause_and_emit(Lane::Semantic, PauseReason::UserPaused);
        governor.observe_memory(ceiling + 1);
        assert_eq!(
            governor.lane_pauses()[1],
            Some(PauseReason::UserPaused),
            "the user pause remains the primary reason"
        );
        assert!(governor.lane_has_pause(Lane::Semantic, PauseReason::MemoryPressure));
        assert!(!governor.lane_has_pause(Lane::Fast, PauseReason::MemoryPressure));
    }

    // SPEC-0007-R33: disk pressure pauses both lanes with a typed reason.
    #[test]
    fn disk_full_pauses_indexing_with_a_typed_reason() {
        let (governor, events) = build_governor(ac(), false);
        let receiver = events.subscribe();
        governor.set_lane_pause_and_emit(Lane::Fast, Some(PauseReason::DiskFull));
        assert!(matches!(
            receiver.recv().expect("event"),
            IndexerEvent::LanePaused {
                lane: Lane::Fast,
                reason: PauseReason::DiskFull
            }
        ));
        assert_eq!(governor.lane_pauses()[0], Some(PauseReason::DiskFull));
        assert_eq!(governor.lane_pauses()[1], None);
    }

    // SPEC-0007-R34: the user pause stops new work and never touches committed
    // data or search.
    #[test]
    fn user_pause_stops_new_work() {
        let (governor, _) = build_governor(ac(), false);
        governor.set_mode(GovernorMode::Paused).expect("paused");
        let status = governor.status();
        assert_eq!(status.mode, GovernorMode::Paused);
        assert!(!status.allow_discrete_gpu);
        // The lanes report the user pause through the status snapshot.
        let lane = governor.lane_status(Lane::Fast, LaneStatus::idle(Lane::Fast));
        assert_eq!(lane.paused, Some(PauseReason::UserPaused));
    }

    // SPEC-0007-R31: the battery policy pauses only the semantic lane.
    #[test]
    fn battery_policy_pauses_only_the_semantic_lane() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let events = Arc::new(EventBus::default());
        let governor = Governor::new(
            GovernorCeilings {
                battery_behavior: BatteryBehavior::PauseSemantic,
                ..GovernorCeilings::default()
            },
            power.clone(),
            events,
            Control::new(),
            Arc::new(SystemClock),
            false,
        );
        *power.0.lock().expect("power") = PowerSource::Battery;
        governor.refresh_power();
        let pauses = governor.lane_pauses();
        assert_eq!(pauses[0], None, "the fast lane keeps running");
        assert_eq!(pauses[1], Some(PauseReason::BatteryPolicy));
        assert_eq!(pauses[2], None);
    }

    fn pause_semantic_governor(
        power: Arc<FakePower>,
        clock: Arc<dyn Clock>,
    ) -> (Arc<Governor>, Arc<EventBus>) {
        let events = Arc::new(EventBus::default());
        let governor = Governor::new(
            GovernorCeilings {
                battery_behavior: BatteryBehavior::PauseSemantic,
                ..GovernorCeilings::default()
            },
            power,
            events.clone(),
            Control::new(),
            clock,
            false,
        );
        (governor, events)
    }

    // SPEC-0007 §5.1, R5: full speed started on battery is allowed, so a later
    // battery observation is not an AC loss and does not end it.
    #[test]
    fn full_speed_started_on_battery_survives_refresh() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Battery)));
        let (governor, _events) = build_governor(power.clone(), false);
        governor
            .set_mode(GovernorMode::FullSpeed)
            .expect("full speed");
        let status = governor.refresh_power();
        assert_eq!(status.mode, GovernorMode::FullSpeed);
        assert_eq!(status.power, PowerSource::Battery);
        // Plugging in and unplugging again is a real AC loss.
        *power.0.lock().expect("power") = PowerSource::Ac;
        assert_eq!(governor.refresh_power().mode, GovernorMode::FullSpeed);
        *power.0.lock().expect("power") = PowerSource::Battery;
        let status = governor.refresh_power();
        assert_eq!(status.mode, GovernorMode::Default);
        assert_eq!(status.reason, ModeChangeReason::PowerLost);
    }

    // SPEC-0007 §5.8: `pause_semantic` applies in `default` only; full speed
    // keeps indexing on battery (ADR-0025 item 4).
    #[test]
    fn battery_policy_does_not_pause_semantic_in_full_speed() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Battery)));
        let (governor, _events) = pause_semantic_governor(power, Arc::new(SystemClock));
        governor.refresh_power();
        assert_eq!(
            governor.lane_pauses()[1],
            Some(PauseReason::BatteryPolicy),
            "default on battery pauses the semantic lane"
        );
        governor
            .set_mode(GovernorMode::FullSpeed)
            .expect("full speed");
        assert_eq!(governor.lane_pauses()[1], None, "full speed lifts it");
        governor.refresh_power();
        assert_eq!(governor.lane_pauses()[1], None, "and refresh keeps it off");
        governor.set_mode(GovernorMode::Default).expect("default");
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::BatteryPolicy));
    }

    // SPEC-0007-R8, §5.8: the battery pause and its release are typed events.
    #[test]
    fn battery_pause_emits_typed_lane_events() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let (governor, events) = pause_semantic_governor(power.clone(), Arc::new(SystemClock));
        let receiver = events.subscribe();
        *power.0.lock().expect("power") = PowerSource::Battery;
        governor.refresh_power();
        let seen: Vec<IndexerEvent> = receiver.try_iter().collect();
        assert!(seen.iter().any(|event| matches!(
            event,
            IndexerEvent::LanePaused {
                lane: Lane::Semantic,
                reason: PauseReason::BatteryPolicy
            }
        )));
        *power.0.lock().expect("power") = PowerSource::Ac;
        governor.refresh_power();
        let seen: Vec<IndexerEvent> = receiver.try_iter().collect();
        assert!(seen.iter().any(|event| matches!(
            event,
            IndexerEvent::LaneResumed {
                lane: Lane::Semantic
            }
        )));
        assert_eq!(governor.lane_pauses(), [None; 3]);
    }

    // SPEC-0007 §5.8: the battery pause never clobbers another ceiling's reason.
    #[test]
    fn battery_policy_keeps_memory_pressure_reason() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let (governor, _events) = pause_semantic_governor(power.clone(), Arc::new(SystemClock));
        governor.set_lane_pause(Lane::Semantic, Some(PauseReason::MemoryPressure));
        *power.0.lock().expect("power") = PowerSource::Battery;
        governor.refresh_power();
        *power.0.lock().expect("power") = PowerSource::Ac;
        governor.refresh_power();
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::MemoryPressure));
    }

    // SPEC-0007 §5.8: `Unknown` behaves as AC and never pauses.
    #[test]
    fn unknown_power_never_pauses() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Unknown)));
        let (governor, _events) = pause_semantic_governor(power, Arc::new(SystemClock));
        governor
            .set_mode(GovernorMode::FullSpeed)
            .expect("full speed");
        let status = governor.refresh_power();
        assert_eq!(status.mode, GovernorMode::FullSpeed);
        governor.set_mode(GovernorMode::Default).expect("default");
        assert_eq!(governor.lane_pauses(), [None; 3]);
    }

    // WP-8.5: the lanes read power at most once per poll interval, on the
    // injected clock.
    #[test]
    fn poll_power_reads_at_most_once_per_interval() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let clock = Arc::new(FakeClock::new(10_000));
        let (governor, _events) = pause_semantic_governor(power.clone(), clock.clone());
        assert!(governor.poll_power().is_some(), "the first poll reads");
        *power.0.lock().expect("power") = PowerSource::Battery;
        assert!(governor.poll_power().is_none(), "inside the interval");
        assert_eq!(governor.status().power, PowerSource::Ac);
        clock.advance(crate::indexing::POWER_POLL_INTERVAL_MS);
        let status = governor.poll_power().expect("due again");
        assert_eq!(status.power, PowerSource::Battery);
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::BatteryPolicy));
    }

    #[test]
    fn disk_loop_preserves_battery_and_memory_pause_reasons() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Battery)));
        let clock = Arc::new(FakeClock::new(10_000));
        let (governor, _events) = pause_semantic_governor(power, clock);
        governor.refresh_power();
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::BatteryPolicy));

        let ceiling = governor.ceilings().effective_memory_ceiling();
        governor.observe_memory(ceiling.saturating_add(1024));
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::MemoryPressure));

        // The disk is full, and then there is room again.
        governor.add_lane_pause_and_emit(Lane::Semantic, PauseReason::DiskFull);
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::DiskFull));

        governor.clear_lane_pause_and_emit(Lane::Semantic, PauseReason::DiskFull);
        assert_eq!(
            governor.lane_pauses()[1],
            Some(PauseReason::MemoryPressure),
            "clearing DiskFull must preserve active MemoryPressure"
        );

        // Once memory recovers, BatteryPolicy must still remain active.
        governor.observe_memory(1);
        assert_eq!(
            governor.lane_pauses()[1],
            Some(PauseReason::BatteryPolicy),
            "clearing MemoryPressure must preserve active BatteryPolicy"
        );
    }

    // SPEC-0007-R31, ADR-0071: a 64 GB workstation with healthy free RAM never
    // pauses or throttles at 1.75–3.5 GB RSS.
    #[test]
    fn high_ram_host_never_pauses_at_floor_when_available_ram_is_healthy() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let clock = Arc::new(FakeClock::new(10_000));
        let (governor, _events) = pause_semantic_governor(power, clock);
        let snap = MemorySnapshot {
            process_used_bytes: 3_500_000_000, // 3.5 GB (2× the 1.75 GB floor)
            host_total_bytes: 64_000_000_000,  // 64 GB workstation -> 16 GB dynamic ceiling
            host_available_bytes: 40_000_000_000, // 40 GB free
        };
        assert_eq!(governor.observe_memory_snapshot(snap), None);
        assert_eq!(governor.lane_pauses()[1], None);
        assert_eq!(governor.indexing_batch_scale(), 100);
        assert!(!governor.should_shrink_arena());
        assert_eq!(governor.effective_memory_ceiling_bytes(), 16_000_000_000);
    }

    // SPEC-0007-R31, ADR-0071: low host available RAM triggers protective
    // pressure even when process RSS is below the dynamic ceiling, and recovers
    // once available RAM rises above 1.5× the reserve.
    #[test]
    fn low_host_available_ram_triggers_and_recovers_memory_pressure() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let clock = Arc::new(FakeClock::new(10_000));
        let (governor, _events) = pause_semantic_governor(power, clock);
        let host_total = 16 * 1024 * 1024 * 1024; // 16 GiB -> reserve = 1.6 GiB
        let reserve = GovernorCeilings::host_available_reserve_bytes(host_total);
        let low = MemorySnapshot {
            process_used_bytes: 1_000_000_000, // well below 4 GB process ceiling
            host_total_bytes: host_total,
            host_available_bytes: reserve - 1,
        };
        assert_eq!(
            governor.observe_memory_snapshot(low),
            Some((PauseReason::MemoryPressure, true))
        );
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::MemoryPressure));

        // Slightly above reserve (inside 1.5× hysteresis band) stays paused.
        let mid = MemorySnapshot {
            host_available_bytes: reserve + 1,
            ..low
        };
        assert_eq!(governor.observe_memory_snapshot(mid), None);
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::MemoryPressure));

        // Above 1.5× reserve recovers cleanly.
        let healthy = MemorySnapshot {
            host_available_bytes: reserve * 3 / 2,
            ..low
        };
        assert_eq!(
            governor.observe_memory_snapshot(healthy),
            Some((PauseReason::MemoryPressure, false))
        );
        assert_eq!(governor.lane_pauses()[1], None);
    }

    // SPEC-0007-R50, ADR-0071: relief escalates Stage 1 -> Stage 2 -> Stage 3
    // and stops immediately as soon as any stage recovers memory.
    #[test]
    fn memory_pressure_escalates_stages_only_until_recovered() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let clock = Arc::new(FakeClock::new(10_000));
        let (governor, _events) = pause_semantic_governor(power, clock);
        let ceiling = GovernorCeilings::R3_BUDGET_BYTES;
        let high = MemorySnapshot {
            process_used_bytes: ceiling + 1024,
            host_total_bytes: 0,
            host_available_bytes: 0,
        };
        let low = MemorySnapshot {
            process_used_bytes: ceiling / 2,
            host_total_bytes: 0,
            host_available_bytes: 0,
        };

        assert_eq!(
            governor.observe_memory_snapshot(high),
            Some((PauseReason::MemoryPressure, true))
        );
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::Relieve(crate::indexing::PressureReliefStage::IndexingAndStore)
        );
        // Still high -> escalates to Stage 2.
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::Relieve(crate::indexing::PressureReliefStage::RerankerAndTrim)
        );
        // Stage 2 recovered -> stops before Stage 3!
        assert_eq!(
            governor.memory_pressure_step(low, false),
            MemoryPressureAction::ResumeRecovered
        );
        assert_eq!(governor.lane_pauses()[1], None);
    }

    // SPEC-0007-R55, ADR-0071: crawl mode clamps batch caps to (4, 1024) and
    // re-enters Stage 1 relief after completing one micro-window if still high.
    #[test]
    fn crawl_mode_clamps_batch_caps_and_releases_between_windows() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let clock = Arc::new(FakeClock::new(10_000));
        let (governor, _events) = pause_semantic_governor(power, clock.clone());
        let ceiling = GovernorCeilings::R3_BUDGET_BYTES;
        let high = MemorySnapshot {
            process_used_bytes: ceiling + 50_000_000,
            host_total_bytes: 0,
            host_available_bytes: 0,
        };

        governor.observe_memory_snapshot(high);
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::Relieve(crate::indexing::PressureReliefStage::IndexingAndStore)
        );
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::Relieve(crate::indexing::PressureReliefStage::RerankerAndTrim)
        );
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::Relieve(
                crate::indexing::PressureReliefStage::IdleEmbedderAndTrim
            )
        );
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::WaitCooldown
        );

        // Advance clock past initial 5 s cooldown -> crawl window granted!
        clock.advance(INITIAL_PRESSURE_COOLDOWN_MS);
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::ResumeCrawl
        );
        assert!(governor.is_crawl_mode());
        assert!(governor.should_shrink_arena());
        let hint = governor.hint();
        assert_eq!(hint.indexing_max_batch_size, CRAWL_MAX_BATCH_SIZE);
        assert_eq!(hint.indexing_max_batch_tokens, CRAWL_MAX_BATCH_TOKENS);
        assert_eq!(governor.lane_pauses()[1], None);

        // Completing the micro-window while still high re-enters MemoryPressure
        // at Stage 1 so the indexing session drops between crawl windows.
        governor.note_indexing_window_completed_snapshot(high);
        assert!(!governor.is_crawl_mode());
        assert_eq!(governor.lane_pauses()[1], Some(PauseReason::MemoryPressure));
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::Relieve(crate::indexing::PressureReliefStage::IndexingAndStore)
        );
    }

    // SPEC-0007-R55, ADR-0071: exponential backoff doubles up to 30 s and resets
    // to 5 s as soon as memory recovers.
    #[test]
    fn crawl_mode_resets_backoff_once_memory_recovers() {
        let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
        let clock = Arc::new(FakeClock::new(0));
        let (governor, _events) = pause_semantic_governor(power, clock.clone());
        let ceiling = GovernorCeilings::R3_BUDGET_BYTES;
        let high = MemorySnapshot {
            process_used_bytes: ceiling + 10_000,
            host_total_bytes: 0,
            host_available_bytes: 0,
        };
        let low = MemorySnapshot {
            process_used_bytes: ceiling / 2,
            host_total_bytes: 0,
            host_available_bytes: 0,
        };

        // First cycle: 5 s cooldown.
        governor.observe_memory_snapshot(high);
        for _ in 0..3 {
            assert!(matches!(
                governor.memory_pressure_step(high, false),
                MemoryPressureAction::Relieve(_)
            ));
        }
        clock.advance(INITIAL_PRESSURE_COOLDOWN_MS);
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::ResumeCrawl
        );
        governor.note_indexing_window_completed_snapshot(high);

        // Second cycle: 10 s cooldown (5 s is no longer enough).
        for _ in 0..3 {
            assert!(matches!(
                governor.memory_pressure_step(high, false),
                MemoryPressureAction::Relieve(_)
            ));
        }
        clock.advance(INITIAL_PRESSURE_COOLDOWN_MS);
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::WaitCooldown
        );
        clock.advance(INITIAL_PRESSURE_COOLDOWN_MS);
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::ResumeCrawl
        );

        // Recovering resets backoff back to INITIAL_PRESSURE_COOLDOWN_MS (5 s).
        governor.note_indexing_window_completed_snapshot(low);
        governor.observe_memory_snapshot(high);
        for _ in 0..3 {
            assert!(matches!(
                governor.memory_pressure_step(high, false),
                MemoryPressureAction::Relieve(_)
            ));
        }
        clock.advance(INITIAL_PRESSURE_COOLDOWN_MS);
        assert_eq!(
            governor.memory_pressure_step(high, false),
            MemoryPressureAction::ResumeCrawl
        );
    }

    // SPEC-0007-R55, ADR-0071: property test proving no absorbing deadlock state
    // exists for any sequence of memory readings and bounded clock advances.
    #[test]
    fn governor_memory_state_machine_never_deadlocks() {
        use proptest::prelude::*;
        proptest!(|(readings in proptest::collection::vec(1u64..10_000_000_000u64, 1..25))| {
            let power = Arc::new(FakePower(std::sync::Mutex::new(PowerSource::Ac)));
            let clock = Arc::new(FakeClock::new(0));
            let (governor, _events) = pause_semantic_governor(power, clock.clone());
            for used in readings {
                let snap = MemorySnapshot {
                    process_used_bytes: used,
                    host_total_bytes: 0,
                    host_available_bytes: 0,
                };
                governor.observe_memory_snapshot(snap);
                if governor.lane_has_pause(Lane::Semantic, PauseReason::MemoryPressure) {
                    // Within at most 3 relief steps + MAX_PRESSURE_COOLDOWN_MS, the
                    // governor MUST grant forward progress (either recovered or crawl).
                    let mut progressed = false;
                    for _ in 0..8 {
                        match governor.memory_pressure_step(snap, false) {
                            MemoryPressureAction::Relieve(_) => {}
                            MemoryPressureAction::WaitCooldown => {
                                clock.advance(MAX_PRESSURE_COOLDOWN_MS);
                            }
                            MemoryPressureAction::ResumeRecovered
                            | MemoryPressureAction::ResumeCrawl
                            | MemoryPressureAction::NotPaused => {
                                progressed = true;
                                break;
                            }
                        }
                    }
                    prop_assert!(progressed, "governor must never deadlock under memory pressure");
                    if governor.is_crawl_mode() {
                        let hint = governor.hint();
                        prop_assert!(hint.indexing_max_batch_size <= CRAWL_MAX_BATCH_SIZE);
                        prop_assert!(hint.indexing_max_batch_tokens <= CRAWL_MAX_BATCH_TOKENS);
                        governor.note_indexing_window_completed_snapshot(snap);
                    }
                }
            }
        });
    }
}
