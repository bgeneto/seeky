//! The generation manager: background blue/green rebuilds that never take
//! search down (SPEC-0006 §5.3, R34-R40).
//!
//! The store owns the lifecycle (build, promote, collect); this module is the
//! engine side the spec assigns to it: it turns a model swap into an explicit
//! recipe change, fills a `building` generation with the files that still need
//! vectors, resumes an interrupted build without re-embedding what is already
//! committed or cached, and asks for promotion when the fill is complete.
//!
//! Nothing here starts a generation from hardware detection or a provider
//! change inside one parity group (ADR-0025, R40): `space_key` excludes those,
//! and the caller only reaches this module after comparing recipes.

use crate::Result;
use seeky_core::{
    BAND_BULK, ChannelId, GenerationConflict, GenerationId, JobTrigger, Lane, NewJob, RelPath,
    StoreError,
};
use seeky_store::{Store, WriteCommand};
use std::sync::atomic::{AtomicBool, Ordering};

/// Test hook: when set, [`backfill_active`] queues nothing, so a test can hold
/// the field-bug F2 state (files with no vector and no semantic job) open
/// (SPEC-0017-R12). Process-wide; only a test binary of its own sets it.
static BACKFILL_DISABLED: AtomicBool = AtomicBool::new(false);

/// Turn the active-generation backfill off for the rest of the process.
#[doc(hidden)]
pub fn disable_backfill_for_test() {
    BACKFILL_DISABLED.store(true, Ordering::SeqCst);
}

/// Enqueue one semantic job per file that still lacks a vector in `generation`.
///
/// Returns how many files were queued. A file whose passages are all committed
/// is never queued, which is what makes a resume free of re-embedding.
fn enqueue_targets(store: &Store, generation: GenerationId) -> Result<usize> {
    let targets = {
        let snapshot = store.read()?;
        snapshot.rebuild_targets(generation)?
    };
    enqueue_semantic(store, generation, targets)
}

/// One semantic job per `(root_id, rel_path)` in `generation`, in one write.
fn enqueue_semantic(
    store: &Store,
    generation: GenerationId,
    targets: Vec<(String, String)>,
) -> Result<usize> {
    if targets.is_empty() {
        return Ok(0);
    }
    let now = crate::indexing::now_ms();
    let jobs: Vec<NewJob> = targets
        .into_iter()
        .map(|(root_id, rel_path)| NewJob {
            root_id,
            rel_path: RelPath(rel_path),
            lane: Lane::Semantic,
            trigger: JobTrigger::BulkScan,
            priority: BAND_BULK,
            generation,
            enqueued_at_ms: now,
        })
        .collect();
    let queued = jobs.len();
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(jobs))?
        .wait()?;
    Ok(queued)
}

/// The text channel's `building` generation, when one exists.
fn building_text(store: &Store) -> Result<Option<GenerationId>> {
    Ok(store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel == ChannelId::text())
        .and_then(|status| status.building))
}

/// Queue every file that still lacks a vector in the **active** text
/// generation (field bug F2, plan §16).
///
/// The first model after a lexical-only start is promoted at zero vectors and
/// its coverage "grows in place" (store `promote`, ADR-0018): this is what
/// makes it grow. Files the keyword pass committed before any model existed
/// were enqueued with no semantic job, and a reconcile or Reindex skips them
/// as unchanged, so without this they are never embedded.
///
/// It needs no loaded model: the queued rows are what make the semantic lane
/// load one. A no-op when the active generation has no embedding space, and
/// while a `building` generation exists, which [`resume_build`] fills instead
/// (the active one is about to be replaced). A file whose passages are all
/// committed is never queued, and a file whose semantic row is already
/// pending is left alone (no write, its retry backoff kept), so calling this
/// on every open writes nothing once the backlog is queued. Returns how many
/// files it queued.
pub(crate) fn backfill_active(store: &Store) -> Result<usize> {
    if BACKFILL_DISABLED.load(Ordering::SeqCst) || building_text(store)?.is_some() {
        return Ok(0);
    }
    let targets = {
        let snapshot = store.read()?;
        let Some(active) = snapshot
            .text()
            .filter(|text| text.space_key.is_some())
            .map(|text| text.generation)
        else {
            return Ok(0);
        };
        (active, snapshot.backfill_targets(active)?)
    };
    enqueue_semantic(store, targets.0, targets.1)
}

/// Files the active generation has no vector for and no pending semantic
/// job (SPEC-0017-R12): work nothing will ever do. `None` while a `building`
/// generation exists (it is the one being filled) or the active generation has
/// no embedding space; otherwise the generation and the file count.
///
/// The F2 backfill queues these at open and at every model load, so a count
/// above zero at run time means a path that strands files again.
pub(crate) fn unqueued_backlog(store: &Store) -> Result<Option<(GenerationId, usize)>> {
    if building_text(store)?.is_some() {
        return Ok(None);
    }
    let snapshot = store.read()?;
    let Some(active) = snapshot
        .text()
        .filter(|text| text.space_key.is_some())
        .map(|text| text.generation)
    else {
        return Ok(None);
    };
    let files = snapshot.backfill_targets(active)?.len();
    Ok((files > 0).then_some((active, files)))
}

/// Throttles and de-duplicates the R12 warning: the check runs at most once
/// per [`StallMonitor::INTERVAL_MS`], and a warning repeats only when the
/// stranded count changes.
#[derive(Debug, Default)]
pub(crate) struct StallMonitor {
    next_check_ms: i64,
    reported: Option<usize>,
}

impl StallMonitor {
    /// The shortest time between two checks.
    pub(crate) const INTERVAL_MS: i64 = 60_000;

    /// Whether a check is due at `now_ms`; a due check arms the next one.
    pub(crate) fn due(&mut self, now_ms: i64) -> bool {
        if now_ms < self.next_check_ms {
            return false;
        }
        self.next_check_ms = now_ms.saturating_add(Self::INTERVAL_MS);
        true
    }

    /// The count to warn about after a check found `count` stranded files:
    /// `Some` once per distinct non-zero count; zero re-arms the warning.
    pub(crate) fn observe(&mut self, count: usize) -> Option<usize> {
        if count == 0 {
            self.reported = None;
            return None;
        }
        if self.reported == Some(count) {
            return None;
        }
        self.reported = Some(count);
        Some(count)
    }
}

/// Go on with the text channel's background build once no lane has work left:
/// queue the files that are new or that changed since it began, and take the
/// generation into use when none lacks a vector any more (SPEC-0007-R21).
///
/// Only the end of a job asks for the promotion otherwise, and neither a file
/// that leaves the index nor one without a job has one. Returns how many files
/// it queued; without a build it does nothing.
pub(crate) fn finish_build(store: &Store) -> Result<usize> {
    let Some(building) = building_text(store)? else {
        return Ok(0);
    };
    let files = store.read()?.untried_targets(building)?;
    let queued = enqueue_semantic(store, building, files)?;
    if queued == 0 {
        try_promote(store)?;
    }
    Ok(queued)
}

/// Resume the text channel's background build, if there is one (R34, R38),
/// and otherwise backfill the active generation ([`backfill_active`]).
///
/// Called on every open and whenever the engine installs a model. It queues
/// only files whose vectors the generation does not hold yet, and asks for
/// promotion in case the build was already complete when the process stopped.
pub(crate) fn resume_build(store: &Store) -> Result<Option<GenerationId>> {
    let Some(building) = building_text(store)? else {
        // A failed backfill leaves the backlog for the next open or model
        // load; it never fails the load that called it.
        if let Err(error) = backfill_active(store) {
            tracing::warn!(error = %error, "active-generation backfill failed");
        }
        return Ok(None);
    };
    enqueue_targets(store, building)?;
    let _ = try_promote(store)?;
    Ok(Some(building))
}

/// Promote the text channel's building generation when its build is complete
/// (SPEC-0006-R35).
///
/// "Complete" is stronger than R35's coverage floor: every file must already
/// hold a vector in the candidate. Asking earlier would replace an active
/// generation that still has a backlog with an equally empty one and strand the
/// active generation's queued work. A refusal is the normal state of an
/// incomplete build, not an error; the active generation keeps serving and the
/// next completed job asks again. Returns the generation that became active.
pub(crate) fn try_promote(store: &Store) -> Result<Option<GenerationId>> {
    let Some(building) = building_text(store)? else {
        return Ok(None);
    };
    // Cheap early-out: a ready row still queued means the build is not done.
    {
        let snapshot = store.read()?;
        if !snapshot
            .ready_jobs(Lane::Semantic, Some(building), 1)?
            .is_empty()
        {
            return Ok(None);
        }
    }
    // Authoritative completeness: no file may still lack a vector.
    {
        let snapshot = store.read()?;
        if !snapshot.rebuild_targets(building)?.is_empty() {
            return Ok(None);
        }
    }
    match store
        .writer()
        .submit(WriteCommand::Promote(building))?
        .wait()
    {
        Ok(_) => {
            // Collect the superseded generation now that nothing must read it;
            // the store waits for any pinned snapshot (R37).
            let _ = store.writer().submit(WriteCommand::CollectGarbage)?.wait();
            Ok(Some(building))
        }
        Err(StoreError::GenerationConflict(
            // Not complete, or no build any more: another thread asked first.
            GenerationConflict::BelowCoverage(_)
            | GenerationConflict::NotCaughtUp(_)
            | GenerationConflict::NotBuilding(_),
        )) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0017-R12: at most one check per interval.
    #[test]
    fn stall_checks_are_throttled_to_the_interval() {
        let mut monitor = StallMonitor::default();
        assert!(monitor.due(1_000));
        assert!(!monitor.due(1_000 + StallMonitor::INTERVAL_MS - 1));
        assert!(monitor.due(1_000 + StallMonitor::INTERVAL_MS));
    }

    // SPEC-0017-R12: one warning per distinct stranded count; a cleared
    // backlog re-arms it.
    #[test]
    fn stall_warning_repeats_only_when_the_count_changes() {
        let mut monitor = StallMonitor::default();
        assert_eq!(monitor.observe(0), None);
        assert_eq!(monitor.observe(4_630), Some(4_630));
        assert_eq!(monitor.observe(4_630), None, "same count, no repeat");
        assert_eq!(monitor.observe(12), Some(12), "a new count warns again");
        assert_eq!(monitor.observe(0), None);
        assert_eq!(
            monitor.observe(12),
            Some(12),
            "cleared, then stranded again"
        );
    }
}
