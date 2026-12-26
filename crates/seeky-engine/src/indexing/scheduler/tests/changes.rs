//! What a reported change does to the queue and to the index (SPEC-0007-R42,
//! §5.2).

use super::scopes::{TestResult, add_folder, job, paused};
use super::*;

/// Hand a change over as the watcher does, and wait until it is applied.
pub(super) fn report(harness: &Harness, name: &str, kind: ChangeKind) {
    harness.scheduler.submit(FileChangeEvent {
        root_id: harness.root.clone(),
        rel_path: RelPath(name.into()),
        kind,
        observed_at_ms: harness.clock.now_ms(),
        file_key: None,
    });
    let applied = harness.scheduler.wait_for_intake(Duration::from_secs(60));
    assert!(applied, "the change is applied");
}

/// Put a file into the index, whatever the index would take in. The index knows it
/// as it is on the disk, if it is there.
pub(super) fn commit(harness: &Harness, name: &str) -> TestResult {
    commit_with(harness, name, Vec::new())
}

pub(super) fn commit_with(
    harness: &Harness,
    name: &str,
    passages: Vec<seeky_store::PassageRecord>,
) -> TestResult {
    let path = harness._dir.join("corpus").join(name);
    let ext = path.extension().expect("an extension");
    let not_there = FileSignature {
        size: 4,
        modified_ns: 1,
    };
    let signature = std::fs::metadata(&path)
        .as_ref()
        .map_or(not_there, FileSignature::from_metadata);
    let file = FileRecord {
        root_id: harness.root.clone(),
        title: name.into(),
        ext: ext.to_string_lossy().into_owned(),
        path,
        size: signature.size,
        modified: signature.modified_ns / 1_000_000_000,
        modified_ns: signature.modified_ns,
        file_key: None,
        language: None,
        doc_context: None,
        lossy_replacements: 0,
        extract_recipe: None,
        content: "text".into(),
    };
    let commit = WriteCommand::CommitFile {
        file,
        passages,
        jobs_done: Vec::new(),
    };
    harness.store.writer().submit(commit)?.wait()?;
    Ok(())
}

/// Save an exclusion. The lanes hear of it through [`read_exclusions`].
pub(super) fn exclude(harness: &Harness, pattern: &str) -> TestResult {
    let patterns = (
        crate::exclusions::PATTERNS_KEY.to_owned(),
        serde_json::to_string(&[pattern])?,
    );
    let save = WriteCommand::Settings(vec![patterns]);
    harness.store.writer().submit(save)?.wait()?;
    Ok(())
}

/// Lets the lanes hear of the saved exclusions.
pub(super) fn read_exclusions(harness: &Harness) -> impl Fn() + Send + use<> {
    let control = harness.scheduler.inner.control.clone();
    let store = harness.store.clone();
    move || {
        control.exclusions.reload(&store).expect("exclusions");
    }
}

// SPEC-0007-R42: what the index would not take in leaves it all the same: a code
// file while code is off, a kind of file that Seeky does not read, and a file in
// an excluded folder.
#[test]
fn removal_bypasses_the_ingress_gate() -> TestResult {
    let harness = paused("removal-gate", &[])?;
    exclude(&harness, "private/")?;
    read_exclusions(&harness)();
    let known = || harness.store.read()?.known_rel_paths(&harness.root);
    for name in ["tool.rs", "old.unknown", "private/note.txt"] {
        commit(&harness, name)?;
        report(&harness, name, ChangeKind::Modified);
        assert_eq!(known()?, [name], "the gate keeps a change out");
        assert_eq!(harness.counts()?[0].pending, 0, "{name}");

        report(&harness, name, ChangeKind::Removed);
        assert_eq!(known()?, [""; 0], "{name}");
        assert_eq!(harness.counts()?[0].pending, 0, "{name}");
    }
    harness.finish();
    Ok(())
}

// SPEC-0007-R42: the jobs of a removed path end with it, in every lane and for
// every index, and so do those of the files below it. No other job does.
#[test]
fn removal_finishes_pending_jobs_as_vanished() -> TestResult {
    let harness = paused("removal-jobs", &[])?;
    let write = |command| harness.store.writer().submit(command)?.wait();
    let none = GenerationId(0);
    let active = harness.store.ensure_text_generation(space_recipe("one"))?;
    write(WriteCommand::BeginGeneration(space_recipe("two")))?;
    let building = harness.store.read()?.building_generations()?[0];
    let other = add_folder(&harness, "other", "a.txt")?;

    let gone = [
        job(&harness, "folder/a.txt", Lane::Fast, none),
        job(&harness, "folder/a.txt", Lane::Semantic, active),
        job(&harness, "folder/a.txt", Lane::Semantic, building),
        job(&harness, "folder/a.txt", Lane::Visual, none),
        job(&harness, "folder/in/b.txt", Lane::Fast, none),
        job(&harness, "file.txt", Lane::Fast, none),
    ];
    let mut kept = [
        job(&harness, "folder.txt", Lane::Fast, none),
        job(&harness, "folder-2/a.txt", Lane::Fast, none),
        job(&harness, "my/folder/a.txt", Lane::Fast, none),
        job(&harness, "file.txt.md", Lane::Fast, none),
        job(&harness, "folder/a.txt", Lane::Fast, none),
    ];
    kept[4].root_id = other;
    let jobs = gone.iter().chain(&kept).cloned().collect();
    write(WriteCommand::EnqueueJobs(jobs))?;

    report(&harness, "folder", ChangeKind::Removed);
    report(&harness, "file.txt", ChangeKind::Removed);
    let snapshot = harness.store.read()?;
    let state = |job: &NewJob| -> Result<_, Box<dyn std::error::Error>> {
        let row = snapshot.job_row(&job.root_id, &job.rel_path.0, job.lane, job.generation)?;
        let row = row.expect("the row of a job stays");
        Ok((row.state, row.last_error))
    };
    for job in &gone {
        let vanished = (JobState::Skipped, Some(JobErrorKind::Vanished));
        assert_eq!(state(job)?, vanished, "{job:?}");
    }
    for job in &kept {
        assert_eq!(state(job)?, (JobState::Pending, None), "{job:?}");
    }
    drop(snapshot);
    harness.finish();
    Ok(())
}

// SPEC-0007-R42: what a change says is old news when its file is gone by then, or
// when a folder has taken its name.
#[test]
fn a_change_of_a_file_that_is_gone_takes_it_out() -> TestResult {
    let harness = paused("gone-change", &[])?;
    std::fs::create_dir_all(harness._dir.join("corpus").join("folder.txt"))?;
    for name in ["gone.txt", "folder.txt"] {
        commit(&harness, name)?;
        report(&harness, name, ChangeKind::Modified);
        let known = harness.store.read()?.known_rel_paths(&harness.root)?;
        assert_eq!(known, [""; 0], "{name}");
    }
    harness.finish();
    Ok(())
}

// SPEC-0007-R36: that nothing can be read about a file now does not mean that it
// did not change. The lane tries again, or says why it cannot read it.
#[test]
fn a_change_of_a_file_that_cannot_be_looked_at_waits_for_the_lane() -> TestResult {
    let harness = paused("unreadable-change", &[])?;
    // No system takes a name of this length, so it answers every question with an
    // error that does not say "there is no such file".
    let unreadable = |letter: &str| RelPath(format!("{}.txt", letter.repeat(300)));
    let (saved, renamed, listed) = (unreadable("a"), unreadable("b"), unreadable("c"));
    commit(&harness, "old.txt")?;
    report(&harness, &saved.0, ChangeKind::Modified);
    let from = RelPath("old.txt".into());
    report(&harness, &renamed.0, ChangeKind::Renamed { from });

    // The walk of a reindex saw it a moment ago.
    let root = harness
        .store
        .read()?
        .get_root(&harness.root)?
        .expect("a root");
    let path = absolute_path(&root.path, &listed.0);
    let file = crate::indexing::reconcile::ObservedFile {
        path: path.to_string_lossy().into_owned(),
        rel_path: listed.0.clone(),
        signature: FileSignature {
            size: 4,
            modified_ns: 1,
        },
        file_key: None,
    };
    let (tracker, _summary) = ScopeTracker::new(ReindexScope::All);
    queue_changed(
        &harness.scheduler.inner,
        &tracker,
        &root,
        &[file],
        &mut crate::indexing::reconcile::JobsByPath::new(),
    )?;

    let snapshot = harness.store.read()?;
    assert_eq!(snapshot.file_id_by_rel_path(&root.id, "old.txt")?, None);
    for name in [saved, renamed, listed] {
        let row = snapshot.job_row(&root.id, &name.0, Lane::Fast, GenerationId(0))?;
        let state = row.map(|row| row.state);
        assert_eq!(state, Some(JobState::Pending), "{}", &name.0[..1]);
    }
    drop(snapshot);
    harness.finish();
    Ok(())
}

// SPEC-0007 §5.2, "Latest change wins": a file that changed while a lane read it
// stays in the queue. That is no failure, so it counts no attempt.
#[test]
fn an_interrupted_job_stays_in_the_queue_and_runs_again() -> TestResult {
    let harness = Harness::new(
        "interrupted",
        retry_config(1),
        vec![Reply::Stop],
        Reply::Done,
        None,
        false,
    )?;
    let ended = || {
        harness
            .row()
            .is_ok_and(|row| row.state != JobState::Pending)
    };
    assert!(wait_until(ended), "the job runs again");
    let row = harness.row()?;
    assert_eq!((row.state, row.attempts), (JobState::Done, 0));
    assert_eq!(harness.executor.calls(), 2);
    harness.finish();
    Ok(())
}
