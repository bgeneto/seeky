//! The volume of an index for a test, also for the tests in `tests/`.

use seeky_store::{DiskSpace, TestHooks};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

pub const MIB: u64 = 1024 * 1024;
pub const GIB: u64 = 1024 * MIB;

/// A test says how much is free, and whether SQLite finds room for a commit.
#[derive(Clone)]
pub struct Volume {
    pub free: Arc<AtomicU64>,
    /// How often the free space was asked for.
    pub looks: Arc<AtomicUsize>,
    /// How often SQLite was asked to commit.
    pub tries: Arc<AtomicUsize>,
    /// So many commits still fit.
    commits: Arc<AtomicUsize>,
}

impl DiskSpace for Volume {
    fn free_bytes(&self) -> std::io::Result<u64> {
        self.looks.fetch_add(1, Ordering::SeqCst);
        Ok(self.free.load(Ordering::SeqCst))
    }
}

impl Volume {
    pub fn new() -> Self {
        Self {
            free: Arc::new(AtomicU64::new(100 * GIB)),
            looks: Arc::default(),
            tries: Arc::default(),
            commits: Arc::new(AtomicUsize::new(usize::MAX)),
        }
    }

    /// Hooks with which SQLite refuses the commits that do not fit.
    pub fn hooks(&self) -> TestHooks {
        let (commits, tries) = (Arc::clone(&self.commits), Arc::clone(&self.tries));
        let limit = move || {
            tries.fetch_add(1, Ordering::SeqCst);
            let fits = commits.try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                if left == usize::MAX {
                    Some(left)
                } else {
                    left.checked_sub(1)
                }
            });
            let sql = if fits.is_ok() {
                "PRAGMA max_page_count = 4294967294;"
            } else {
                "PRAGMA max_page_count = 1;
                 CREATE TABLE no_room AS SELECT zeroblob(10000000) AS bytes;"
            };
            Some(sql.to_owned())
        };
        TestHooks {
            before_commit_sql: Some(Arc::new(limit)),
            ..TestHooks::default()
        }
    }

    /// The disk is full, as another program can make it.
    pub fn fill(&self) {
        self.fill_after(0);
    }

    /// The disk is full after `commits` more commits.
    pub fn fill_after(&self, commits: usize) {
        self.free.store(0, Ordering::SeqCst);
        self.refuse_after(commits);
    }

    /// Only `commits` more commits fit, whatever is said to be free.
    pub fn refuse_after(&self, commits: usize) {
        self.commits.store(commits, Ordering::SeqCst);
    }

    /// There is more room than there ever was.
    pub fn make_room(&self) {
        self.refuse_after(usize::MAX);
        self.free.store(200 * GIB, Ordering::SeqCst);
    }
}
