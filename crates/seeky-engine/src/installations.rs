//! One installation, repair, or removal at a time (SPEC-0013-R50).
//!
//! Everything that the engine installs, repairs, or removes takes a turn here,
//! in front of the lock of the provisioner, which only refuses. An action of the
//! user waits for its turn and is never refused. What runs by itself starts only
//! when nothing runs and no action waits, and an action that arrives sets its
//! token: a download ends, and a proof or a change of a pack goes to its end.

use seeky_core::CancelToken;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

#[derive(Default)]
pub(crate) struct Installations {
    turns: Mutex<Turns>,
    changed: Condvar,
}

#[derive(Default)]
struct Turns {
    busy: bool,
    users_waiting: usize,
    /// The token of what holds the turn and runs by itself.
    background: Option<CancelToken>,
    /// The app ends: nothing runs by itself any more.
    closed: bool,
}

/// The turn, until it is dropped.
pub(crate) struct Turn<'a>(&'a Installations);

impl Installations {
    /// The turn of an action of the user.
    pub(crate) fn user(&self) -> Turn<'_> {
        let mut turns = self.turns();
        turns.users_waiting += 1;
        if let Some(cancel) = &turns.background {
            cancel.cancel();
        }
        while turns.busy {
            turns = self.wait(turns);
        }
        turns.users_waiting -= 1;
        turns.busy = true;
        Turn(self)
    }

    /// The turn of something that runs by itself, or none when the app ends.
    pub(crate) fn background(&self, cancel: &CancelToken) -> Option<Turn<'_>> {
        let mut turns = self.turns();
        while !turns.closed && (turns.busy || turns.users_waiting > 0) {
            turns = self.wait(turns);
        }
        if turns.closed {
            return None;
        }
        turns.busy = true;
        turns.background = Some(cancel.clone());
        Some(Turn(self))
    }

    /// The app ends.
    pub(crate) fn close(&self) {
        let mut turns = self.turns();
        turns.closed = true;
        if let Some(cancel) = &turns.background {
            cancel.cancel();
        }
        self.changed.notify_all();
    }

    /// How many actions of the user wait for the turn.
    pub(crate) fn users_waiting(&self) -> usize {
        self.turns().users_waiting
    }

    fn turns(&self) -> MutexGuard<'_, Turns> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, turns: MutexGuard<'a, Turns>) -> MutexGuard<'a, Turns> {
        self.changed
            .wait(turns)
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut turns = self.0.turns();
        turns.busy = false;
        turns.background = None;
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    const LIMIT: Duration = Duration::from_secs(60);

    fn until(condition: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !condition() {
            assert!(start.elapsed() < LIMIT, "it did not happen");
            std::thread::yield_now();
        }
    }

    /// A thread that takes the turn of the user, says so, and keeps it until
    /// the test lets it go.
    fn user(
        installations: &Arc<Installations>,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let installations = Arc::clone(installations);
        let (has, had) = channel();
        let (go, held) = channel::<()>();
        std::thread::spawn(move || {
            let _turn = installations.user();
            has.send(()).expect("told");
            let _ = held.recv();
        });
        (had, go)
    }

    // SPEC-0013-R50
    #[test]
    fn an_action_of_the_user_ends_the_token_and_waits_for_the_turn() {
        let installations = Arc::new(Installations::default());
        let cancel = CancelToken::new();
        let background = installations.background(&cancel).expect("nothing runs");

        let (had, _go) = user(&installations);
        until(|| installations.users_waiting() == 1);

        assert!(cancel.is_cancelled());
        assert!(had.try_recv().is_err(), "it waits for the turn");
        drop(background);
        had.recv_timeout(LIMIT).expect("the turn of the user");
    }

    // SPEC-0013-R50
    #[test]
    fn the_background_waits_for_the_user_and_for_those_who_wait() {
        let installations = Arc::new(Installations::default());
        let (had, first) = user(&installations);
        had.recv_timeout(LIMIT).expect("the first action");
        let (had, second) = user(&installations);
        until(|| installations.users_waiting() == 1);
        let (done, ran) = channel();
        let waiting = Arc::clone(&installations);
        let background = std::thread::spawn(move || {
            let cancel = CancelToken::new();
            let turn = waiting.background(&cancel);
            done.send(turn.is_some()).expect("told");
        });

        drop(first);
        had.recv_timeout(LIMIT).expect("the second action is first");
        assert!(ran.try_recv().is_err());
        drop(second);

        assert!(ran.recv_timeout(LIMIT).expect("the background"));
        background.join().expect("background");
    }

    // SPEC-0013-R50: the end of the app ends what runs by itself.
    #[test]
    fn the_end_of_the_app_ends_the_background() {
        let installations = Arc::new(Installations::default());
        let running = CancelToken::new();
        let turn = installations.background(&running).expect("nothing runs");
        let waiting = Arc::clone(&installations);
        let next = std::thread::spawn(move || waiting.background(&CancelToken::new()).is_some());

        installations.close();

        assert!(running.is_cancelled());
        assert!(!next.join().expect("waiting"), "no turn after the end");
        drop(turn);
        let _user = installations.user();
    }
}
