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

/// Enqueue one semantic job per file that still lacks a vector in `generation`.
///
/// Returns how many files were queued. A file whose passages are all committed
/// is never queued, which is what makes a resume free of re-embedding.
fn enqueue_targets(store: &Store, generation: GenerationId) -> Result<usize> {
    let targets = {
        let snapshot = store.read()?;
        snapshot.rebuild_targets(generation)?
    };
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

/// Resume the text channel's background build, if there is one (R34, R38).
///
/// Called on every open and whenever the engine installs a model. It queues
/// only files whose vectors the generation does not hold yet, and asks for
/// promotion in case the build was already complete when the process stopped.
pub(crate) fn resume_build(store: &Store) -> Result<Option<GenerationId>> {
    let Some(building) = building_text(store)? else {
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
            GenerationConflict::BelowCoverage(_) | GenerationConflict::NotCaughtUp(_),
        )) => Ok(None),
        Err(error) => Err(error.into()),
    }
}
