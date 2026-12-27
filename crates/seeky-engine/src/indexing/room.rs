//! Waiting for room on the disk (SPEC-0007-R33).
//!
//! While there is none, Seeky does nothing by itself, and nobody takes note of what
//! the disk refused. When there is room again, the engine does what it does at a
//! start, so nothing is lost. What the user asks for is tried all the while: it may
//! need little, or make room.

use super::{Clock, EventBus, Governor};
use seeky_core::{IndexerEvent, Lane, PauseReason, StorageEvent};
use seeky_store::Store;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// So much must be freed before the disk is tried again. With less, the next file
/// could find it full again.
const FREED_BYTES: u64 = 16 * 1024 * 1024;
/// After this time it is tried again in any case: the free space that a system
/// reports can be wrong, for example when a quota is used up.
const LONGEST_WAIT_MS: i64 = 30 * 60 * 1000;

#[derive(Default)]
struct Waits {
    /// Everything that Seeky does by itself, after a full disk.
    all: Option<FullDisk>,
    /// The build of a new generation, after a low disk: the free bytes with which it
    /// begins or goes on.
    build: Option<u64>,
}

/// What does not wait for room any more after a look at the disk.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Over {
    Nothing,
    Build,
    All,
}

struct FullDisk {
    enough_bytes: u64,
    at_latest_ms: i64,
}

pub(crate) struct Room {
    store: Store,
    governor: Arc<Governor>,
    events: Arc<EventBus>,
    clock: Arc<dyn Clock>,
    waits: Mutex<Waits>,
}

/// Whether the disk has no room for what Seeky does by itself.
pub(super) fn no_room(store: &Store, governor: &Governor) -> bool {
    // In this order: a full disk pauses the lanes before the store takes writes again.
    store.writes_paused() || governor.lane_has_pause(Lane::Fast, PauseReason::DiskFull)
}

impl Room {
    pub(super) fn new(
        store: Store,
        governor: Arc<Governor>,
        events: Arc<EventBus>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            store,
            governor,
            events,
            clock,
            waits: Mutex::default(),
        }
    }

    fn waits(&self) -> MutexGuard<'_, Waits> {
        self.waits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The store told of a refusal. Nothing waits when writes were resumed since:
    /// there may be room now, and the wait would look for even more.
    pub(super) fn refused(&self) {
        let waits = self.waits();
        if self.store.writes_paused() {
            self.wait_for_room(waits);
        }
    }

    /// The disk is full.
    #[cfg(test)]
    pub(super) fn full(&self) {
        self.wait_for_room(self.waits());
    }

    fn wait_for_room(&self, mut waits: MutexGuard<'_, Waits>) {
        // The first refusal decides: a later one can be told when there is room again.
        waits.all.get_or_insert_with(|| {
            // SPEC-0017-R8: logged when the wait begins.
            crate::diagnostics::storage_event(&StorageEvent::DiskFull);
            let free = self.store.free_bytes().unwrap_or(u64::MAX);
            FullDisk {
                enough_bytes: free.saturating_add(FREED_BYTES),
                at_latest_ms: self.clock.now_ms().saturating_add(LONGEST_WAIT_MS),
            }
        });
        for lane in [Lane::Fast, Lane::Semantic] {
            self.governor
                .add_lane_pause_and_emit(lane, PauseReason::DiskFull);
        }
        // After the pauses, so that nothing but a command of the user is tried from here on.
        let _ = self.store.resume_writes();
        // Who looked at the room meanwhile was told to come back.
        self.governor.control().wake();
    }

    /// Too little is free for the build of a new generation, which needs `needed`
    /// bytes to begin. Everything else goes on (SPEC-0006-R39).
    pub(super) fn low(&self, needed: u64, available: u64) {
        let least = self.store.min_free_bytes().saturating_add(needed);
        let enough_bytes = least.saturating_add(FREED_BYTES);
        if self.waits().build.replace(enough_bytes).is_none() {
            crate::diagnostics::storage_event(&StorageEvent::LowDisk { available });
        }
        self.events.emit(IndexerEvent::LanePaused {
            lane: Lane::Semantic,
            reason: PauseReason::DiskFull,
        });
    }

    /// Nobody hears of a refusal, and nobody looks at the disk, until it is dropped.
    #[cfg(test)]
    pub(super) fn hold(&self) -> impl Drop + '_ {
        self.waits()
    }

    /// Whether everything that Seeky does by itself waits.
    pub(super) fn is_full(&self) -> bool {
        self.waits().all.is_some()
    }

    /// Whether the build of a new generation waits.
    pub(super) fn build_waits(&self) -> bool {
        self.waits().build.is_some()
    }

    /// Look at the free space, if something waits for it, and end the waits that are
    /// over.
    pub(super) fn look(&self) -> Over {
        let mut waits = self.waits();
        let nothing_waits = waits.all.is_none() && waits.build.is_none();
        // While writes are paused, a refusal is on its way to `full`.
        if nothing_waits || self.store.writes_paused() {
            return Over::Nothing;
        }
        let free = self.store.free_bytes().unwrap_or(0);
        let now = self.clock.now_ms();
        let mut over = Over::Nothing;
        if waits.build.take_if(|enough| free >= *enough).is_some() {
            self.governor.emit_lane_pauses();
            over = Over::Build;
        }
        let may_fit = |full: &mut FullDisk| free >= full.enough_bytes || now >= full.at_latest_ms;
        if waits.all.take_if(may_fit).is_some() {
            // A commit that is refused from here on found the disk as it was before.
            let _ = self.store.resume_writes();
            for lane in [Lane::Fast, Lane::Semantic] {
                self.governor
                    .clear_lane_pause_and_emit(lane, PauseReason::DiskFull);
            }
            over = Over::All;
        }
        over
    }
}
