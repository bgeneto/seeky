//! Watcher safety and recovery policy (ADR-0092, SPEC-0007-R63): the pure
//! parts, kept apart from `engine.rs` so they are tested without a
//! filesystem watcher.
//!
//! - [`watcher_config`] builds every root watcher: no symlink following (the
//!   indexer's walk rule) and no access events.
//! - [`classify`] maps one `notify` error to a [`WatchErrorClass`], for setup
//!   and callback errors alike.
//! - [`WatchRecovery`] is the per-root runtime state of degraded roots: when to
//!   retry the watcher and when to reconcile the root instead.
//! - [`WatchQueue`] limits the events that wait for the worker.

mod queue;

pub(crate) use queue::{Waiting, WatchQueue};

use crate::exclusions::RootExclusions;
use crate::indexer;
use seeky_core::HealthIssueKind;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// The configuration of every root watcher (ADR-0092 §1).
pub(crate) fn watcher_config() -> notify::Config {
    notify::Config::default()
        .with_follow_symlinks(false)
        .with_event_kinds(notify::EventKindMask::CORE)
}

/// The class of one watcher error (ADR-0092 §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WatchErrorClass {
    /// A stale path, a stale watch, or a (defensive) symlink loop.
    Benign,
    /// Permission denied under a path the indexer excludes (ADR-0079).
    Ignored,
    /// Permission denied under an included path: the rest stays watched.
    Partial,
    /// The OS watch limit.
    ResourceLimit,
    /// The watcher could not start, or the root itself is gone.
    Unavailable,
    /// A configuration the backend refuses: retrying cannot help.
    InternalPermanent,
    /// Any other failure.
    InternalTransient,
}

impl WatchErrorClass {
    /// The health issue kind this class raises, if any.
    pub(crate) fn issue_kind(self) -> Option<HealthIssueKind> {
        match self {
            Self::Benign | Self::Ignored => None,
            Self::Partial => Some(HealthIssueKind::Partial),
            Self::ResourceLimit => Some(HealthIssueKind::ResourceLimit),
            Self::Unavailable => Some(HealthIssueKind::Unavailable),
            Self::InternalPermanent | Self::InternalTransient => Some(HealthIssueKind::Internal),
        }
    }

    /// Whether the root's watcher is dropped: silently watching part of a
    /// root after a limit or a failure is worse than a clear fallback.
    pub(crate) fn drops_watcher(self) -> bool {
        matches!(
            self,
            Self::ResourceLimit
                | Self::Unavailable
                | Self::InternalPermanent
                | Self::InternalTransient
        )
    }

    /// Whether the engine retries on a timer. A partial root (the permission
    /// will not fix itself) and a permanent failure retry only on open or on
    /// request.
    pub(crate) fn retries_automatically(self) -> bool {
        matches!(
            self,
            Self::ResourceLimit | Self::Unavailable | Self::InternalTransient
        )
    }

    /// A stable label for logs (SPEC-0017-R17).
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Benign => "benign",
            Self::Ignored => "ignored",
            Self::Partial => "partial",
            Self::ResourceLimit => "resource_limit",
            Self::Unavailable => "unavailable",
            Self::InternalPermanent => "internal_permanent",
            Self::InternalTransient => "internal",
        }
    }
}

/// The message `notify` reports for a symlink loop.
const SYMLINK_LOOP: &str = "symbolic link loop";

/// Classify one watcher error for `root` (ADR-0092 §2).
///
/// `at_start` marks an error from installing the root's watch: nothing is
/// installed then, so no class that keeps watching applies.
pub(crate) fn classify(
    error: &notify::Error,
    root: &Path,
    exclusions: &RootExclusions,
    at_start: bool,
) -> WatchErrorClass {
    use notify::ErrorKind;
    let names_root = error.paths.iter().any(|path| path == root);
    let class = match &error.kind {
        ErrorKind::PathNotFound if names_root => WatchErrorClass::Unavailable,
        ErrorKind::PathNotFound | ErrorKind::WatchNotFound => WatchErrorClass::Benign,
        ErrorKind::Generic(message) if message == SYMLINK_LOOP => WatchErrorClass::Benign,
        ErrorKind::Io(io) if io.kind() == std::io::ErrorKind::NotFound && !names_root => {
            // A child vanished while the watch was being installed.
            WatchErrorClass::Benign
        }
        ErrorKind::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied => {
            if names_root {
                WatchErrorClass::Unavailable
            } else if !error.paths.is_empty()
                && error
                    .paths
                    .iter()
                    .all(|path| is_excluded(root, exclusions, path))
            {
                WatchErrorClass::Ignored
            } else {
                WatchErrorClass::Partial
            }
        }
        ErrorKind::Io(io) if is_out_of_watches(io) => WatchErrorClass::ResourceLimit,
        ErrorKind::MaxFilesWatch => WatchErrorClass::ResourceLimit,
        ErrorKind::WatchStartFailed => WatchErrorClass::Unavailable,
        ErrorKind::InvalidConfig(_) => WatchErrorClass::InternalPermanent,
        _ => WatchErrorClass::InternalTransient,
    };
    if at_start
        && matches!(
            class,
            WatchErrorClass::Benign | WatchErrorClass::Ignored | WatchErrorClass::Partial
        )
    {
        WatchErrorClass::Unavailable
    } else {
        class
    }
}

/// Whether the indexer excludes `path` under `root` (ADR-0079).
fn is_excluded(root: &Path, exclusions: &RootExclusions, path: &Path) -> bool {
    // Only a folder can refuse a watch.
    path.starts_with(root)
        && path != root
        && (exclusions.excludes_path(root, path, true) || indexer::is_hidden_under(root, path))
}

/// `ENOSPC` from `inotify_add_watch`: the per-user watch limit.
fn is_out_of_watches(io: &std::io::Error) -> bool {
    cfg!(target_os = "linux") && io.raw_os_error() == Some(28)
}

/// Automatic watcher retries (ADR-0092 §3).
pub(crate) const RETRY_BACKOFF: [Duration; 4] = [
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(30 * 60),
];

/// Reconciles of a degraded root (ADR-0092 §4).
pub(crate) const FALLBACK_RECONCILE_BACKOFF: [Duration; 3] = [
    Duration::from_secs(10 * 60),
    Duration::from_secs(30 * 60),
    Duration::from_secs(2 * 60 * 60),
];

/// Restarts of a panicked watch worker (ADR-0092 §7).
pub(crate) const WORKER_RESTART_BACKOFF: [Duration; 4] = [
    Duration::from_millis(100),
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
];

/// The delay of step `step` of a backoff table, capped at its last entry.
pub(crate) fn backoff(table: &[Duration], step: u32) -> Duration {
    let index = usize::try_from(step).unwrap_or(usize::MAX);
    table
        .get(index)
        .or_else(|| table.last())
        .copied()
        .unwrap_or_default()
}

/// How a degraded state changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Transition {
    /// The root was healthy.
    Entered,
    /// The root was degraded with another class.
    Changed,
    /// The same class again.
    Repeated,
}

/// Work the recovery schedule says is due.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RecoveryAction {
    /// Try to start the root's watcher again.
    Retry(String),
    /// Reconcile the root, since live updates are missing.
    Reconcile(String),
}

#[derive(Clone, Debug)]
struct DegradedRoot {
    class: WatchErrorClass,
    retries: u32,
    retry_at: Option<Instant>,
    fallbacks: u32,
    fallback_at: Instant,
}

/// The runtime state of degraded roots (ADR-0092 §3, §4). A root that is not
/// here is either watched normally or not watched by the user's choice.
#[derive(Debug, Default)]
pub(crate) struct WatchRecovery {
    roots: HashMap<String, DegradedRoot>,
    /// Roots with a batch of changes that could not be applied.
    lost_batches: HashMap<String, LostBatch>,
}

/// The walks that make up for the lost batches of a root.
#[derive(Debug)]
struct LostBatch {
    /// When the next walk is due; `None` when none is owed.
    walk_at: Option<Instant>,
    /// The earliest time of the walk for a batch that is lost later.
    not_before: Instant,
    walks: u32,
}

impl WatchRecovery {
    /// Record a failure of `root_id` at `now`.
    pub(crate) fn degrade(
        &mut self,
        root_id: &str,
        class: WatchErrorClass,
        now: Instant,
    ) -> Transition {
        if let Some(root) = self.roots.get_mut(root_id) {
            let transition = if root.class == class {
                Transition::Repeated
            } else {
                Transition::Changed
            };
            root.class = class;
            if !class.retries_automatically() {
                root.retry_at = None;
            } else if root.retry_at.is_none() {
                root.retry_at = Some(now + backoff(&RETRY_BACKOFF, root.retries));
            }
            return transition;
        }
        self.roots.insert(
            root_id.to_string(),
            DegradedRoot {
                class,
                retries: 0,
                retry_at: class
                    .retries_automatically()
                    .then(|| now + backoff(&RETRY_BACKOFF, 0)),
                fallbacks: 0,
                fallback_at: now + backoff(&FALLBACK_RECONCILE_BACKOFF, 0),
            },
        );
        Transition::Entered
    }

    /// A batch of changes of `root_id` was lost: owe a walk of the root. The
    /// first is due at once; later ones keep the fallback backoff, so a store
    /// that keeps failing does not walk a busy folder without a pause.
    pub(crate) fn owe_walk(&mut self, root_id: &str, now: Instant) {
        let batch = self
            .lost_batches
            .entry(root_id.to_string())
            .or_insert(LostBatch {
                walk_at: None,
                not_before: now,
                walks: 0,
            });
        // A quiet time as long as the last step starts the backoff again.
        let last = FALLBACK_RECONCILE_BACKOFF[FALLBACK_RECONCILE_BACKOFF.len() - 1];
        if now.saturating_duration_since(batch.not_before) >= last {
            batch.walks = 0;
        }
        batch.walk_at.get_or_insert(now.max(batch.not_before));
    }

    /// A due retry failed again with `class`.
    pub(crate) fn retry_failed(&mut self, root_id: &str, class: WatchErrorClass, now: Instant) {
        if let Some(root) = self.roots.get_mut(root_id) {
            root.class = class;
            root.retries = root.retries.saturating_add(1);
            root.retry_at = class
                .retries_automatically()
                .then(|| now + backoff(&RETRY_BACKOFF, root.retries));
        }
    }

    /// The root recovered or left: forget it. Returns its last class.
    pub(crate) fn recover(&mut self, root_id: &str) -> Option<WatchErrorClass> {
        self.roots.remove(root_id).map(|root| root.class)
    }

    /// Whether `root_id` is degraded.
    pub(crate) fn is_degraded(&self, root_id: &str) -> bool {
        self.roots.contains_key(root_id)
    }

    /// When `root_id` retries next, if it retries automatically.
    pub(crate) fn retry_at(&self, root_id: &str) -> Option<Instant> {
        self.roots.get(root_id).and_then(|root| root.retry_at)
    }

    /// The earliest time any action is due.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.roots
            .values()
            .flat_map(|root| [root.retry_at, Some(root.fallback_at)])
            .chain(self.lost_batches.values().map(|batch| batch.walk_at))
            .flatten()
            .min()
    }

    /// Take the actions due at `now`. A retry is handed out once: the caller
    /// reports a failure through [`WatchRecovery::retry_failed`] or a success
    /// through [`WatchRecovery::recover`]. A reconcile reschedules itself on
    /// the fallback backoff.
    pub(crate) fn due(&mut self, now: Instant) -> Vec<RecoveryAction> {
        let mut actions = Vec::new();
        for (root_id, root) in &mut self.roots {
            if root.retry_at.is_some_and(|at| at <= now) {
                root.retry_at = None;
                actions.push(RecoveryAction::Retry(root_id.clone()));
            }
            if root.fallback_at <= now {
                root.fallbacks = root.fallbacks.saturating_add(1);
                root.fallback_at = now + backoff(&FALLBACK_RECONCILE_BACKOFF, root.fallbacks);
                actions.push(RecoveryAction::Reconcile(root_id.clone()));
            }
        }
        for (root_id, batch) in &mut self.lost_batches {
            if batch.walk_at.is_some_and(|at| at <= now) {
                batch.walk_at = None;
                batch.not_before = now + backoff(&FALLBACK_RECONCILE_BACKOFF, batch.walks);
                batch.walks = batch.walks.saturating_add(1);
                actions.push(RecoveryAction::Reconcile(root_id.clone()));
            }
        }
        actions.sort();
        actions.dedup();
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        PathBuf::from("/watched/root")
    }

    fn io(kind: std::io::ErrorKind) -> notify::Error {
        notify::Error::io(std::io::Error::from(kind))
    }

    // SPEC-0007-R63
    #[test]
    fn watcher_config_disables_symlink_following() {
        assert!(!watcher_config().follow_symlinks());
        // The library default follows them, which is what looped (issue #213).
        assert!(notify::Config::default().follow_symlinks());
    }

    // SPEC-0007-R63
    #[test]
    fn watcher_config_drops_access_events() {
        let kinds = watcher_config().event_kinds();
        assert_eq!(kinds, notify::EventKindMask::CORE);
        assert!(!kinds.contains(notify::EventKindMask::ACCESS_OPEN));
        assert!(!kinds.contains(notify::EventKindMask::ACCESS_CLOSE));
    }

    // SPEC-0007-R63
    #[test]
    fn a_lost_batch_owes_one_walk_and_then_waits() {
        let minutes = |minutes: u64| Duration::from_secs(minutes * 60);
        let walk = || vec![RecoveryAction::Reconcile("root".to_string())];
        let start = Instant::now();
        let mut recovery = WatchRecovery::default();
        recovery.owe_walk("root", start);
        recovery.owe_walk("root", start);
        assert_eq!(recovery.next_deadline(), Some(start));
        assert_eq!(recovery.due(start), walk());
        assert_eq!(recovery.next_deadline(), None, "nothing is owed");

        recovery.owe_walk("root", start + minutes(1));
        assert_eq!(recovery.due(start + minutes(9)), Vec::new());
        assert_eq!(recovery.due(start + minutes(10)), walk());
        recovery.owe_walk("root", start + minutes(11));
        assert_eq!(recovery.next_deadline(), Some(start + minutes(40)));
        assert_eq!(recovery.due(start + minutes(40)), walk());

        // After a long quiet time the next one is due at once again.
        let later = start + minutes(24 * 60);
        recovery.owe_walk("root", later);
        assert_eq!(recovery.due(later), walk());
        recovery.owe_walk("root", later);
        assert_eq!(recovery.next_deadline(), Some(later + minutes(10)));
    }

    // SPEC-0007-R63
    #[test]
    fn path_not_found_is_ignored() {
        let root = root();
        let stale = notify::Error::path_not_found().add_path(root.join("gone.txt"));
        assert_eq!(
            classify(&stale, &root, &RootExclusions::default(), false),
            WatchErrorClass::Benign
        );
        assert_eq!(
            classify(&stale, &root, &RootExclusions::default(), false).issue_kind(),
            None
        );
        let vanished = io(std::io::ErrorKind::NotFound).add_path(root.join("tmp"));
        assert_eq!(
            classify(&vanished, &root, &RootExclusions::default(), false),
            WatchErrorClass::Benign
        );
        let stale_watch = notify::Error::watch_not_found();
        assert_eq!(
            classify(&stale_watch, &root, &RootExclusions::default(), false),
            WatchErrorClass::Benign
        );
        // The root itself missing is not stale: the watcher cannot run.
        let missing_root = notify::Error::path_not_found().add_path(root.clone());
        assert_eq!(
            classify(&missing_root, &root, &RootExclusions::default(), false),
            WatchErrorClass::Unavailable
        );
        assert_eq!(
            classify(
                &notify::Error::path_not_found(),
                &root,
                &RootExclusions::default(),
                true
            ),
            WatchErrorClass::Unavailable
        );
    }

    // SPEC-0007-R63
    #[test]
    fn symlink_loop_is_not_a_health_issue() {
        let root = root();
        let looped = notify::Error::generic(SYMLINK_LOOP).add_path(root.join("loop"));
        let class = classify(&looped, &root, &RootExclusions::default(), false);
        assert_eq!(class, WatchErrorClass::Benign);
        assert_eq!(class.issue_kind(), None);
        assert!(!class.drops_watcher());
    }

    // SPEC-0007-R63
    #[test]
    fn watcher_issue_ignores_excluded_paths() {
        let root = root();
        let excluded =
            io(std::io::ErrorKind::PermissionDenied).add_path(root.join(".cache/secret"));
        assert_eq!(
            classify(&excluded, &root, &RootExclusions::default(), false),
            WatchErrorClass::Ignored
        );
        let build = io(std::io::ErrorKind::PermissionDenied).add_path(root.join("node_modules/x"));
        assert_eq!(
            classify(&build, &root, &RootExclusions::default(), false),
            WatchErrorClass::Ignored
        );
        let included =
            io(std::io::ErrorKind::PermissionDenied).add_path(root.join("Documents/private"));
        let class = classify(&included, &root, &RootExclusions::default(), false);
        assert_eq!(class, WatchErrorClass::Partial);
        assert_eq!(class.issue_kind(), Some(HealthIssueKind::Partial));
        assert!(!class.drops_watcher());
        assert!(!class.retries_automatically());
        let denied_root = io(std::io::ErrorKind::PermissionDenied).add_path(root.clone());
        assert_eq!(
            classify(&denied_root, &root, &RootExclusions::default(), false),
            WatchErrorClass::Unavailable
        );
    }

    // SPEC-0007-R63
    #[test]
    fn resource_and_start_failures_drop_the_watcher() {
        let root = root();
        for (error, class) in [
            (
                notify::Error::new(notify::ErrorKind::MaxFilesWatch),
                WatchErrorClass::ResourceLimit,
            ),
            (
                notify::Error::new(notify::ErrorKind::WatchStartFailed),
                WatchErrorClass::Unavailable,
            ),
            (
                notify::Error::generic("backend died"),
                WatchErrorClass::InternalTransient,
            ),
            (
                notify::Error::new(notify::ErrorKind::InvalidConfig(notify::Config::default())),
                WatchErrorClass::InternalPermanent,
            ),
        ] {
            assert_eq!(
                classify(&error, &root, &RootExclusions::default(), false),
                class
            );
            assert!(class.drops_watcher());
        }
        assert!(!WatchErrorClass::InternalPermanent.retries_automatically());
        assert!(WatchErrorClass::ResourceLimit.retries_automatically());
    }

    // SPEC-0007-R63
    #[test]
    fn retry_backoff_is_bounded() {
        let steps: Vec<_> = (0..10).map(|step| backoff(&RETRY_BACKOFF, step)).collect();
        assert_eq!(steps[0], Duration::from_secs(30));
        assert_eq!(steps[1], Duration::from_secs(120));
        assert_eq!(steps[2], Duration::from_secs(600));
        assert!(
            steps[3..]
                .iter()
                .all(|step| *step == Duration::from_secs(1800))
        );
        assert_eq!(backoff(&RETRY_BACKOFF, u32::MAX), Duration::from_secs(1800));

        let start = Instant::now();
        let mut recovery = WatchRecovery::default();
        recovery.degrade("r1", WatchErrorClass::ResourceLimit, start);
        let mut now = start;
        let mut delays = Vec::new();
        for _ in 0..6 {
            let at = recovery.retry_at("r1").expect("a retry is scheduled");
            delays.push(at - now);
            now = at;
            assert!(
                recovery
                    .due(now)
                    .contains(&RecoveryAction::Retry("r1".into()))
            );
            assert_eq!(recovery.retry_at("r1"), None, "a retry is handed out once");
            recovery.retry_failed("r1", WatchErrorClass::ResourceLimit, now);
        }
        assert_eq!(delays[0], Duration::from_secs(30));
        assert!(
            delays
                .iter()
                .all(|delay| *delay <= Duration::from_secs(1800))
        );
        // No timer for a permanent failure or a partial root.
        recovery.retry_failed("r1", WatchErrorClass::InternalPermanent, now);
        assert_eq!(recovery.retry_at("r1"), None);
        recovery.degrade("r2", WatchErrorClass::Partial, now);
        assert_eq!(recovery.retry_at("r2"), None);
    }

    // SPEC-0007-R63
    #[test]
    fn degraded_watch_reconciles_periodically() {
        let start = Instant::now();
        let mut recovery = WatchRecovery::default();
        recovery.degrade("r1", WatchErrorClass::Partial, start);
        assert!(recovery.due(start).is_empty());
        let mut reconciles = Vec::new();
        for _ in 0..5 {
            let now = recovery.next_deadline().expect("a fallback is scheduled");
            let actions = recovery.due(now);
            assert_eq!(actions, vec![RecoveryAction::Reconcile("r1".into())]);
            reconciles.push(now - start);
        }
        assert_eq!(
            reconciles,
            vec![
                Duration::from_secs(600),
                Duration::from_secs(600 + 1800),
                Duration::from_secs(600 + 1800 + 7200),
                Duration::from_secs(600 + 1800 + 2 * 7200),
                Duration::from_secs(600 + 1800 + 3 * 7200),
            ]
        );
    }

    // SPEC-0007-R63
    #[test]
    fn reconcile_fallback_stops_after_recovery() {
        let start = Instant::now();
        let mut recovery = WatchRecovery::default();
        assert_eq!(
            recovery.degrade("r1", WatchErrorClass::Unavailable, start),
            Transition::Entered
        );
        assert_eq!(
            recovery.degrade("r1", WatchErrorClass::Unavailable, start),
            Transition::Repeated
        );
        assert_eq!(
            recovery.degrade("r1", WatchErrorClass::ResourceLimit, start),
            Transition::Changed
        );
        assert_eq!(recovery.recover("r1"), Some(WatchErrorClass::ResourceLimit));
        assert!(!recovery.is_degraded("r1"));
        assert_eq!(recovery.next_deadline(), None);
        assert!(
            recovery
                .due(start + Duration::from_secs(24 * 3600))
                .is_empty()
        );
    }
}
