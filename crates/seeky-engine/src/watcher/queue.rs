//! The limit of the events that wait between the folder watchers and their
//! worker (SPEC-0007-R20).
//!
//! A big folder that is copied in reports its files faster than the worker takes
//! them. Past the limit the events of a folder are dropped, and one request for a
//! walk of that folder goes in their place: the walk finds the same files (R63).

use notify::event::{Event, EventKind, Flag};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Events that may wait, those of the batch in the worker's hands included. One
/// takes about 300 bytes, and a new file reports about three.
const WATCH_QUEUE: usize = 32_768;

/// Counts the events of every watched folder that wait.
#[derive(Clone)]
pub(crate) struct WatchQueue {
    waiting: Arc<AtomicUsize>,
    limit: Arc<AtomicUsize>,
}

impl WatchQueue {
    pub(crate) fn new() -> Self {
        Self {
            waiting: Arc::default(),
            limit: Arc::new(AtomicUsize::new(WATCH_QUEUE)),
        }
    }

    /// The way in for the events of one folder.
    pub(crate) fn folder(&self) -> WatchedFolder {
        WatchedFolder {
            queue: self.clone(),
            walk_asked: Arc::default(),
        }
    }

    pub(crate) fn waiting(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }

    /// Test hook: another limit.
    pub(crate) fn set_limit(&self, events: usize) {
        self.limit.store(events, Ordering::SeqCst);
    }

    fn enter(&self) -> Option<Waiting> {
        let limit = self.limit.load(Ordering::SeqCst);
        self.waiting
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |waiting| {
                (waiting < limit).then_some(waiting + 1)
            })
            .ok()
            .map(|_| Waiting::Event(Arc::clone(&self.waiting)))
    }
}

/// Stays with a message while it waits. Its end makes room, also when the worker
/// panics with the message in its hands.
pub(crate) enum Waiting {
    Event(Arc<AtomicUsize>),
    Walk(Arc<AtomicBool>),
}

impl Drop for Waiting {
    fn drop(&mut self) {
        match self {
            Self::Event(waiting) => {
                waiting.fetch_sub(1, Ordering::SeqCst);
            }
            Self::Walk(asked) => asked.store(false, Ordering::SeqCst),
        }
    }
}

/// The events of one watched folder on their way into the queue.
pub(crate) struct WatchedFolder {
    queue: WatchQueue,
    /// The request for a walk still waits.
    walk_asked: Arc<AtomicBool>,
}

impl WatchedFolder {
    /// What to send for one event: the event itself, a request for a walk when
    /// there is no room, or nothing while that request waits. The walk starts
    /// after its request was taken, so it sees every change dropped until then.
    pub(crate) fn admit(&self, event: Event) -> Option<(Event, Waiting)> {
        if let Some(waiting) = self.queue.enter() {
            return Some((event, waiting));
        }
        if self.walk_asked.swap(true, Ordering::SeqCst) {
            return None;
        }
        let walk = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        Some((walk, Waiting::Walk(Arc::clone(&self.walk_asked))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::VecDeque;

    const FOLDERS: usize = 3;

    #[derive(Clone, Debug)]
    enum Step {
        /// A file changes in one of the folders.
        Change(usize),
        /// The worker takes this many messages.
        Take(usize),
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            8 => (0..FOLDERS).prop_map(Step::Change),
            1 => (1_usize..40).prop_map(Step::Take),
        ]
    }

    proptest! {
        // SPEC-0007-R20: whatever the number of files and the pace of the worker,
        // what waits stays within the limit. A change that found no room is on the
        // disk before the walk of its folder is asked for.
        #[test]
        fn pipeline_backpressure_is_bounded(
            limit in 0_usize..30,
            steps in proptest::collection::vec(step(), 1..500),
        ) {
            let queue = WatchQueue::new();
            queue.set_limit(limit);
            let folders: Vec<WatchedFolder> = (0..FOLDERS).map(|_| queue.folder()).collect();
            let mut waiting: VecDeque<(usize, Event, Waiting)> = VecDeque::new();
            // Folders with a dropped change that no later walk covers yet.
            let mut lost = [false; FOLDERS];
            for (number, step) in steps.into_iter().chain([Step::Take(usize::MAX)]).enumerate() {
                match step {
                    Step::Change(folder) => {
                        let event = Event::new(EventKind::Any).add_path(number.to_string().into());
                        let room = queue.waiting() < limit;
                        match folders[folder].admit(event.clone()) {
                            Some((sent, guard)) => {
                                prop_assert_eq!(sent == event, room);
                                lost[folder] |= !room;
                                waiting.push_back((folder, sent, guard));
                            }
                            None => {
                                prop_assert!(!room);
                                lost[folder] = true;
                            }
                        }
                    }
                    Step::Take(count) => {
                        for (folder, event, _) in waiting.drain(..count.min(waiting.len())) {
                            lost[folder] &= !event.need_rescan();
                        }
                    }
                }
                let events = waiting.iter().filter(|(_, event, _)| !event.need_rescan()).count();
                prop_assert_eq!(queue.waiting(), events);
                prop_assert!(events <= limit);
                prop_assert!(waiting.len() <= limit + FOLDERS);
            }
            prop_assert_eq!(lost, [false; FOLDERS]);
        }
    }
}
