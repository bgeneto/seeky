//! The sets that the store derives from the index and that can change the order
//! of the results (SPEC-0002-R70). A measurement names their rules, and waits
//! until they are made by the rules of this build.

use crate::high_df::COMMON_TERMS;
use crate::{FILE_IDENTITY_BATCH, Result, Store, WriteCommand, db};
use std::time::{Duration, Instant};

/// The public name of the identities of SPEC-0006-R71 in [`DerivedSet`].
const FILE_IDENTITIES: &str = "file_identities";

/// How long a wait pauses when the writer could not make the sets.
const RETRY: Duration = Duration::from_millis(20);

/// One derived set, without its terms.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DerivedSet {
    /// `common_terms` is the set of SPEC-0006-R44, `file_identities` the
    /// identities of SPEC-0006-R71.
    pub name: &'static str,
    /// The SHA-256 of the rules that make the set, not of its terms.
    pub version: String,
    /// Whether these rules made the set of the index as it is now. For
    /// `common_terms` that is the number of passages, and an index too small for
    /// a set needs none. For `file_identities` it is the mark of the repair.
    pub current: bool,
}

impl Store {
    /// The derived sets, with the version of their rules (SPEC-0002-R70).
    ///
    /// # Errors
    ///
    /// A typed read failure.
    pub fn derived_sets(&self) -> Result<Vec<DerivedSet>> {
        let connection = self.inner.readers.acquire()?;
        let common = self.inner.high_df.is_current(&connection);
        let identities = db::file_identity_repair_needed(&connection);
        self.inner.readers.release(connection);
        Ok(vec![
            DerivedSet {
                name: COMMON_TERMS,
                version: self.inner.high_df.rules().to_string(),
                current: common?,
            },
            DerivedSet {
                name: FILE_IDENTITIES,
                version: db::file_identity_rules(),
                current: !identities?,
            },
        ])
    }

    /// Have each set that is not current made again, and wait for it. `false`
    /// when `timeout` ends first: the page check of a large index is still
    /// owed, or files are still being indexed.
    ///
    /// # Errors
    ///
    /// A typed read failure, or that of the writer.
    pub fn wait_for_derived_sets(&self, timeout: Duration) -> Result<bool> {
        let started = Instant::now();
        loop {
            let sets = self.derived_sets()?;
            if sets.iter().all(|set| set.current) {
                return Ok(true);
            }
            if started.elapsed() >= timeout {
                return Ok(false);
            }
            for set in sets.iter().filter(|set| !set.current) {
                let command = if set.name == FILE_IDENTITIES {
                    // One batch; the next round asks whether more is left.
                    WriteCommand::RepairFileIdentities {
                        max_files: FILE_IDENTITY_BATCH,
                    }
                } else {
                    WriteCommand::WarmHighDf { exact: true }
                };
                let left = timeout.saturating_sub(started.elapsed());
                if let Some(pending) = self.writer.try_submit(command)?
                    && let Some(outcome) = pending.wait_timeout(left)
                {
                    outcome?;
                }
            }
            if self.derived_sets_are_current()? {
                return Ok(true);
            }
            std::thread::sleep(RETRY.min(timeout.saturating_sub(started.elapsed())));
        }
    }

    fn derived_sets_are_current(&self) -> Result<bool> {
        Ok(self.derived_sets()?.iter().all(|set| set.current))
    }
}
