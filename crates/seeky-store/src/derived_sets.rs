//! The sets that the store derives from the index and that can change the order
//! of the results (SPEC-0002-R70). A measurement names their rules, and waits
//! until they are made by the rules of this build.

use crate::high_df::COMMON_TERMS;
use crate::{Result, Store, WriteCommand};
use std::time::{Duration, Instant};

/// How long a wait pauses when the writer could not make the sets.
const RETRY: Duration = Duration::from_millis(20);

/// One derived set, without its terms.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DerivedSet {
    /// `common_terms` is the set of SPEC-0006-R44.
    pub name: &'static str,
    /// The SHA-256 of the rules that make the set, not of its terms.
    pub version: String,
    /// Whether these rules made the set from the number of passages that the
    /// index has now. An index too small for a set needs none.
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
        let current = self.inner.high_df.is_current(&connection);
        self.inner.readers.release(connection);
        Ok(vec![DerivedSet {
            name: COMMON_TERMS,
            version: self.inner.high_df.rules().to_string(),
            current: current?,
        }])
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
            if self.derived_sets_are_current()? {
                return Ok(true);
            }
            let left = timeout.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Ok(false);
            }
            if let Some(warm) = self
                .writer
                .try_submit(WriteCommand::WarmHighDf { exact: true })?
                && let Some(outcome) = warm.wait_timeout(left)
            {
                outcome?;
                if self.derived_sets_are_current()? {
                    return Ok(true);
                }
            }
            std::thread::sleep(RETRY.min(left));
        }
    }

    fn derived_sets_are_current(&self) -> Result<bool> {
        Ok(self.derived_sets()?.iter().all(|set| set.current))
    }
}
