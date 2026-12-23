//! The one deadline of `Engine::shutdown` (SPEC-0007-R67, ADR-0099).

use crate::indexing::InstanceLock;
use seeky_store::{Store, StoreShutdown};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Longest wait of a step that starts after the deadline.
const LATE_STEP: Duration = Duration::from_millis(100);
/// The writer always gets this long to finish what it has begun.
const LEAST_GRACE: Duration = Duration::from_millis(500);

/// When the steps of an exit have to be done.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Deadline(Instant);

impl Deadline {
    pub(crate) fn after(budget: Duration) -> Self {
        Self(Instant::now() + budget)
    }

    /// How long the next step may wait.
    pub(crate) fn step(self) -> Duration {
        self.left().max(LATE_STEP)
    }

    fn left(self) -> Duration {
        self.0.saturating_duration_since(Instant::now())
    }
}

/// Join a thread that ends within `limit`; leave any other behind. `keep_asking`
/// runs while it has not ended.
pub(crate) fn join_within(thread: JoinHandle<()>, limit: Duration, keep_asking: impl Fn()) {
    let until = Instant::now() + limit;
    while !thread.is_finished() {
        if Instant::now() >= until {
            return;
        }
        keep_asking();
        std::thread::sleep(Duration::from_millis(2));
    }
    if thread.join().is_err() {
        tracing::warn!("a worker thread had panicked before the exit");
    }
}

/// Close the store, then release the instance lock, so that a process that opens
/// the store next never meets this one. The lock comes back while the writer
/// still runs: only the end of the process may release it then.
#[must_use]
pub(crate) fn close_store(
    store: Store,
    deadline: Deadline,
    lock: Option<InstanceLock>,
) -> Option<InstanceLock> {
    match store.shutdown_within(deadline.left().max(LEAST_GRACE)) {
        Ok(StoreShutdown::StillRunning) => {
            tracing::warn!("the store writer did not end; the index stays locked until the exit");
            return lock;
        }
        Ok(StoreShutdown::Stopped) => {
            tracing::info!("the exit stopped indexing work; the next start does it again");
        }
        Ok(StoreShutdown::Drained) => {}
        Err(error) => tracing::warn!(error = %error, "the store did not close cleanly"),
    }
    None
}
