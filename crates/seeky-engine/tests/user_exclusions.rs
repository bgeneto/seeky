//! What the user excludes stays out of the index by every way in (ADR-0101,
//! SPEC-0007-R69, R70).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::volume::Volume;
use common::{
    GatedExtraction, NoopEvents, TestDir, TestResult, config, rename_on_disk, wait_until,
};
use seeky_core::{
    GenerationId, HealthIssueKind, JobErrorKind, JobTrigger, Lane, NewJob, PauseReason,
    ReindexScope, RelPath,
};
use seeky_engine::{
    Engine, ExclusionChange, ExclusionRefusal, GovernorMode, SearchRequest, StandIns,
    TestWatchEvent,
};
use seeky_store::{SavedList, Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(30);
type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

/// One added folder whose exclusions are written while no engine runs.
struct World {
    dir: TestDir,
    /// The added folder as the engine saves it. The watcher reports paths below
    /// this form, which differs from `dir` when that has a short (8.3) name.
    corpus: PathBuf,
    reads: Arc<GatedExtraction>,
}

fn json(entries: &[&str]) -> String {
    let entries: Vec<String> = entries.iter().map(|text| (*text).to_owned()).collect();
    SavedList::to_saved(&entries)
}

impl World {
    fn new(name: &str, files: &[&str]) -> Outcome<Self> {
        let dir = TestDir::new(name)?;
        std::fs::create_dir_all(dir.join("corpus"))?;
        let corpus = std::fs::canonicalize(dir.join("corpus"))?;
        let world = Self {
            dir,
            corpus,
            reads: GatedExtraction::new(),
        };
        for file in files {
            world.write(file)?;
        }
        Ok(world)
    }

    fn write(&self, rel: &str) -> Outcome<PathBuf> {
        let path = self.path(rel);
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, format!("The annual budget report called {rel}."))?;
        Ok(path)
    }

    fn path(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.corpus.clone(), |path, name| path.join(name))
    }

    fn store(&self) -> Outcome<Store> {
        let data_dir = config(&self.dir).data_dir;
        Ok(Store::open(
            StoreConfig::new(data_dir.clone()),
            Arc::new(VolumeDiskSpace::new(data_dir)),
        )?)
    }

    fn set(&self, key: &str, value: &str) -> TestResult {
        let store = self.store()?;
        let pair = (key.to_owned(), value.to_owned());
        store
            .writer()
            .submit(WriteCommand::Settings(vec![pair]))?
            .wait()?;
        store.shutdown()?;
        Ok(())
    }

    fn setting(&self, key: &str) -> Outcome<Option<String>> {
        let store = self.store()?;
        let value = store.read()?.get_setting(key)?;
        store.shutdown()?;
        Ok(value)
    }

    /// Add the folder and save both lists while no engine runs. No watcher of
    /// the system is wanted: each test hands over its own changes.
    fn save(&self, patterns: &str, subfolders: &[&str]) -> TestResult {
        let store = self.store()?;
        let path = self.corpus.to_string_lossy().into_owned();
        let submit = |command| -> TestResult {
            store.writer().submit(command)?.wait()?;
            Ok(())
        };
        submit(WriteCommand::AddRoot { path: path.clone() })?;
        let id = store.read()?.get_root_by_path(&path)?.unwrap().id;
        submit(WriteCommand::SetRootWatching {
            id: id.clone(),
            enabled: false,
        })?;
        submit(WriteCommand::SetRootExclusions {
            id,
            subfolders: subfolders.iter().map(|text| (*text).to_owned()).collect(),
        })?;
        store.shutdown()?;
        self.set("index.exclude_patterns", patterns)
    }

    fn open(&self) -> Outcome<Engine> {
        let engine = self.start()?;
        // Before `settle`: the backfills can queue files.
        assert!(engine.wait_for_backfills_for_test(PATIENCE));
        settle(&engine);
        Ok(engine)
    }

    /// Open without waiting for the work that is there.
    fn start(&self) -> Outcome<Engine> {
        let engine = Engine::open_lexical_with_extraction_for_test(
            config(&self.dir),
            Arc::new(NoopEvents),
            self.reads.clone(),
        )?;
        let _ = engine.index_control().wait_for_reconcile(PATIENCE);
        Ok(engine)
    }
}

impl World {
    /// How many times a file was read.
    /// The files that were read, each named once: a check of a folder can queue
    /// a file that a watched change has queued too.
    fn files_read(&self) -> Vec<String> {
        let paths = self.reads.given();
        let mut names: Vec<String> = paths
            .iter()
            .map(|path| {
                let rel = path.strip_prefix(&self.corpus).unwrap_or(path);
                rel.to_string_lossy().replace('\\', "/")
            })
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

fn root_id(engine: &Engine) -> String {
    engine.list_roots().unwrap().remove(0).id
}

/// Wait until every handed-over change is applied and no job waits.
fn settle(engine: &Engine) {
    assert!(engine.wait_for_class_changes(PATIENCE));
    assert!(engine.wait_for_changes_for_test(PATIENCE));
    let idle = || {
        let lanes = engine.index_control().status().lanes;
        lanes
            .iter()
            .all(|lane| lane.pending == 0 && lane.in_flight == 0)
    };
    assert!(wait_until(idle), "the index settles");
}

fn indexed(engine: &Engine) -> Vec<String> {
    engine.known_paths_for_test(&root_id(engine)).unwrap()
}

fn watch(engine: &Engine, events: Vec<TestWatchEvent>) {
    engine
        .submit_watch_events_for_test(&root_id(engine), events)
        .unwrap();
    settle(engine);
}

fn rename(engine: &Engine, from: &Path, to: &Path) -> TestResult {
    std::fs::create_dir_all(to.parent().unwrap())?;
    rename_on_disk(from, to)?;
    watch(
        engine,
        vec![
            TestWatchEvent::RenameFrom(from.to_path_buf()),
            TestWatchEvent::RenameTo(to.to_path_buf()),
        ],
    );
    Ok(())
}

// SPEC-0007-R69
#[test]
fn every_entry_point_refuses_an_excluded_path() -> TestResult {
    let left_out = [
        "Archive/old.txt",
        "Archive/deep/older.txt",
        "p/.venv/lib/readme.txt",
        "p/cache/a.txt",
        "p/my draft.txt",
        "Archive/tool.rs",
    ];
    let world = World::new("excluded-everywhere", &left_out)?;
    world.write("keep.txt")?;
    world.write("p/tool.rs")?;
    world.save(&json(&["*/.venv/*", "cache/", "*draft*"]), &["Archive"])?;

    // The reconcile at the open.
    let engine = world.open()?;
    assert_eq!(indexed(&engine), ["keep.txt"]);
    // A reindex of the folder, of everything, and of one path.
    engine.index_path(&world.dir.join("corpus"))?;
    engine.index_control().reindex(ReindexScope::All)?.wait();
    for path in left_out {
        engine
            .index_control()
            .reindex(ReindexScope::Path {
                root: root_id(&engine),
                rel_path: RelPath(path.to_owned()),
            })?
            .wait();
    }
    settle(&engine);
    assert_eq!(indexed(&engine), ["keep.txt"]);
    // The switch that walks the folder for one class.
    engine.set_code_indexing(true)?;
    settle(&engine);
    assert_eq!(indexed(&engine), ["keep.txt", "p/tool.rs"]);
    // Watched changes, of the files and of the folders above them.
    let mut events: Vec<_> = left_out
        .iter()
        .flat_map(|path| {
            [
                TestWatchEvent::Create(world.path(path)),
                TestWatchEvent::Modify(world.path(path)),
            ]
        })
        .collect();
    events.extend(
        ["Archive", "Archive/deep", "p/.venv", "p/cache", "p"]
            .map(|path| TestWatchEvent::Create(world.path(path))),
    );
    watch(&engine, events);
    assert_eq!(indexed(&engine), ["keep.txt", "p/tool.rs"]);
    assert_eq!(world.files_read(), ["keep.txt", "p/tool.rs"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R69
#[test]
fn a_rename_into_an_excluded_folder_removes_the_entry() -> TestResult {
    let world = World::new("rename-in", &["a.txt", "b.txt", "d/c.txt", "Archive/x.txt"])?;
    world.save(&json(&["cache/"]), &["Archive"])?;
    let engine = world.open()?;
    assert_eq!(indexed(&engine), ["a.txt", "b.txt", "d/c.txt"]);
    rename(&engine, &world.path("a.txt"), &world.path("Archive/a.txt"))?;
    rename(&engine, &world.path("b.txt"), &world.path("p/cache/b.txt"))?;
    assert_eq!(indexed(&engine), ["d/c.txt"]);
    // A folder that gets an excluded name takes its files along.
    rename(&engine, &world.path("d"), &world.path("cache"))?;
    assert_eq!(indexed(&engine), Vec::<String>::new());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R69
#[test]
fn a_rename_out_of_an_excluded_folder_indexes_the_file() -> TestResult {
    let world = World::new("rename-out", &["Archive/a.txt", "cache/b.txt"])?;
    world.save(&json(&["cache/"]), &["Archive"])?;
    let engine = world.open()?;
    assert_eq!(indexed(&engine), Vec::<String>::new());
    rename(&engine, &world.path("Archive/a.txt"), &world.path("a.txt"))?;
    assert_eq!(indexed(&engine), ["a.txt"]);
    // The folder itself.
    rename(&engine, &world.path("cache"), &world.path("kept"))?;
    assert_eq!(indexed(&engine), ["a.txt", "kept/b.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R69: a rule can name the place where the folder arrives.
#[test]
fn a_folder_rename_applies_the_exclusions_to_the_files_inside() -> TestResult {
    let files = ["from/drafts/a.txt", "from/b.txt", "from/keep/c.txt"];
    let world = World::new("rename-folder", &files)?;
    world.save(&json(&["/to/b.txt"]), &["to/drafts"])?;
    let engine = world.open()?;
    assert_eq!(
        indexed(&engine),
        ["from/b.txt", "from/drafts/a.txt", "from/keep/c.txt"]
    );
    rename(&engine, &world.path("from"), &world.path("to"))?;
    assert_eq!(indexed(&engine), ["to/keep/c.txt"]);
    // And the other way round, the files that were left out come in.
    rename(&engine, &world.path("to"), &world.path("from"))?;
    assert_eq!(
        indexed(&engine),
        ["from/b.txt", "from/drafts/a.txt", "from/keep/c.txt"]
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R69: a build or a program that writes all day costs nothing.
#[test]
fn a_burst_in_an_excluded_folder_creates_no_work() -> TestResult {
    const CHANGES: usize = 10_000;
    let world = World::new("burst", &["keep.txt"])?;
    world.save(&json(&["*.log"]), &["Build"])?;
    let engine = world.open()?;
    let reads = world.reads.given().len();
    let commits = engine.store_commit_seq_for_test();
    let events = (0..CHANGES)
        .map(|n| TestWatchEvent::Modify(world.path(&format!("Build/{}/out {n}.txt", n % 50))))
        .collect();
    watch(&engine, events);
    assert_eq!(world.reads.given().len(), reads);
    assert_eq!(engine.store_commit_seq_for_test(), commits, "no job at all");
    assert_eq!(indexed(&engine), ["keep.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R70
#[test]
fn an_unreadable_list_stops_new_files_and_keeps_the_index() -> TestResult {
    // The patterns hold for every folder, a list of subfolders for its own.
    for (name, saved_patterns, subfolders) in [
        ("damaged-patterns", "[\"Archive\"", &[][..]),
        ("refused-pattern", "[\"*\"]", &[]),
        ("refused-subfolder", "[]", &["../elsewhere"]),
    ] {
        let world = World::new(name, &["a.txt", "b.txt", "d/c.txt"])?;
        world.save("[]", &[])?;
        let engine = world.open()?;
        let before = indexed(&engine);
        assert_eq!(before, ["a.txt", "b.txt", "d/c.txt"]);
        engine.shutdown()?;

        world.save(saved_patterns, subfolders)?;
        world.write("new.txt")?;
        std::fs::write(world.path("a.txt"), "changed while Seeky was closed")?;
        let engine = world.open()?;
        let issues = engine.status()?.health.issues;
        let issue = issues
            .iter()
            .find(|issue| issue.kind == HealthIssueKind::ExclusionsUnreadable)
            .expect("health says why");
        assert_eq!(issue.root_id.is_some(), !subfolders.is_empty(), "{name}");
        assert_eq!(
            indexed(&engine),
            before,
            "{name}: nothing new, nothing gone"
        );
        let reads = world.reads.given().len();
        let corpus = world.dir.join("corpus");
        assert!(engine.index_path(&corpus).is_err(), "{name}");
        // The other folders are still indexed, so this one is only left out.
        engine.index_control().reindex(ReindexScope::All)?.wait();
        watch(&engine, vec![TestWatchEvent::Modify(world.path("new.txt"))]);
        assert_eq!(indexed(&engine), before, "{name}");
        assert_eq!(world.reads.given().len(), reads, "{name}");

        // What is gone leaves the index all the same.
        std::fs::remove_file(world.path("b.txt"))?;
        watch(&engine, vec![TestWatchEvent::Remove(world.path("b.txt"))]);
        rename(&engine, &world.path("d"), &world.path("e"))?;
        assert_eq!(indexed(&engine), ["a.txt"], "{name}");

        // A readable list ends all of it.
        let fresh = if subfolders.is_empty() {
            patterns(&["*.md"])
        } else {
            let refused = engine.set_exclusions(&world.subfolder(&engine, "e"));
            assert!(
                refused.is_err(),
                "a list that nobody can read is not edited"
            );
            ExclusionChange::ClearSubfolders {
                root_id: root_id(&engine),
            }
        };
        change(&engine, &fresh);
        assert_eq!(indexed(&engine), ["a.txt", "e/c.txt", "new.txt"], "{name}");
        let issues = engine.status()?.health.issues;
        assert!(
            !issues
                .iter()
                .any(|issue| issue.kind == HealthIssueKind::ExclusionsUnreadable)
        );
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0007-R70: the job of a file that did not change, so that no reconcile
// asks for it again.
#[test]
fn a_held_job_runs_as_soon_as_the_list_is_readable() -> TestResult {
    let world = World::new("held", &["a.txt"])?;
    world.save("[]", &[])?;
    world.open()?.shutdown()?;
    world.save("[\"Archive\"", &[])?;
    let store = world.store()?;
    let root = store.read()?.list_roots()?.remove(0).id;
    let job = NewJob {
        root_id: root.clone(),
        rel_path: RelPath::from("a.txt"),
        lane: Lane::Fast,
        trigger: JobTrigger::Watcher,
        priority: 0,
        generation: GenerationId(0),
        enqueued_at_ms: 1,
    };
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![job]))?
        .wait()?;
    // As an earlier run left it; no test waits for that instant.
    let id = store.read()?.job_ids_for_path(&root, "a.txt")?[0];
    store
        .writer()
        .submit(WriteCommand::DeferJob {
            id,
            attempts: 0,
            not_before_ms: i64::MAX,
            reason: JobErrorKind::Busy,
        })?
        .wait()?;
    store.shutdown()?;

    let engine = world.start()?;
    let _ = engine.index_control().wait_for_reconcile(PATIENCE);
    let waiting = || engine.index_control().status().lanes[0].pending;
    assert_eq!(waiting(), 1, "held, and neither finished nor failed");
    engine.set_exclusions(&patterns(&["*.md"]))?;
    assert!(wait_until(|| waiting() == 0));
    engine.shutdown()?;
    Ok(())
}

fn patterns(patterns: &[&str]) -> ExclusionChange {
    ExclusionChange::Patterns {
        patterns: patterns.iter().map(|text| (*text).to_owned()).collect(),
    }
}

impl World {
    fn subfolder(&self, engine: &Engine, rel: &str) -> ExclusionChange {
        ExclusionChange::AddSubfolder {
            root_id: root_id(engine),
            path: self.path(rel),
        }
    }
}

/// Save a change, wait for the worker and for the reconcile that it starts.
fn change(engine: &Engine, change: &ExclusionChange) {
    let saved = engine.set_exclusions(change).unwrap();
    assert_eq!(saved.refused, []);
    assert!(engine.wait_for_class_changes(PATIENCE));
    let _ = engine.index_control().wait_for_reconcile(PATIENCE);
    settle(engine);
}

// SPEC-0007-R69: the job waited in the queue when its path was excluded.
#[test]
fn a_queued_file_is_not_processed_after_its_exclusion() -> TestResult {
    let world = World::new("queued", &["keep.txt"])?;
    world.save("[]", &[])?;
    let engine = world.open()?;
    let control = engine.index_control();
    control.set_mode(GovernorMode::Paused)?;
    let events = ["Archive/a.txt", "b.draft.txt", "c.txt"]
        .map(|path| TestWatchEvent::Create(world.write(path).unwrap()));
    engine.submit_watch_events_for_test(&root_id(&engine), events.to_vec())?;
    assert!(engine.wait_for_changes_for_test(PATIENCE));
    assert_eq!(indexed(&engine).len(), 4, "three jobs wait");
    engine.set_exclusions(&patterns(&["*.draft.*"]))?;
    engine.set_exclusions(&world.subfolder(&engine, "Archive"))?;
    control.set_mode(GovernorMode::Default)?;
    settle(&engine);
    assert_eq!(indexed(&engine), ["c.txt", "keep.txt"]);
    assert_eq!(world.files_read(), ["c.txt", "keep.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R69: the file was being read when its path was excluded.
#[test]
fn a_job_running_at_its_exclusion_leaves_no_entry() -> TestResult {
    let world = World::new("running", &["keep.txt"])?;
    world.save("[]", &[])?;
    let engine = world.open()?;
    let held = world.reads.gate.lock().unwrap();
    let event = TestWatchEvent::Create(world.write("Archive/a.txt")?);
    engine.submit_watch_events_for_test(&root_id(&engine), vec![event])?;
    let reading = || world.files_read().contains(&"Archive/a.txt".to_owned());
    assert!(wait_until(reading));
    engine.set_exclusions(&world.subfolder(&engine, "Archive"))?;
    drop(held);
    settle(&engine);
    assert_eq!(indexed(&engine), ["keep.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R70: a caller that waits for a scope does not wait for files that
// were taken out of it.
#[test]
fn an_exclusion_ends_the_wait_for_its_files() -> TestResult {
    let world = World::new("scope", &["Archive/a.txt", "b.txt"])?;
    world.save("[]", &["Archive"])?;
    let engine = world.open()?;
    let remove = ExclusionChange::RemoveSubfolder {
        root_id: root_id(&engine),
        subfolder: "Archive".to_owned(),
    };
    engine.index_control().set_mode(GovernorMode::Paused)?;
    engine.set_exclusions(&remove)?;
    assert!(engine.wait_for_class_changes(PATIENCE));
    let scope = engine.index_control().reindex(ReindexScope::All)?;
    engine.set_exclusions(&world.subfolder(&engine, "Archive"))?;
    assert!(engine.wait_for_class_changes(PATIENCE));
    // Still paused, so nothing but the change can end it.
    let _ = scope.wait();
    assert_eq!(indexed(&engine), ["b.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R70
#[test]
fn taking_an_exclusion_back_restores_the_files() -> TestResult {
    let files = ["Archive/a.txt", "Archive/x/b.txt", "c.txt", "p/c.draft.txt"];
    let world = World::new("back", &files)?;
    world.save("[]", &[])?;
    let engine = world.open()?;
    assert_eq!(indexed(&engine), files);
    change(&engine, &world.subfolder(&engine, "Archive"));
    change(&engine, &patterns(&["*.draft.*"]));
    assert_eq!(indexed(&engine), ["c.txt"]);
    let saved = engine.exclusions()?;
    assert_eq!(saved.patterns, ["*.draft.*"]);
    assert_eq!(saved.folders[0].subfolders, ["Archive"]);
    for file in files {
        assert!(world.path(file).is_file(), "{file} stays on the disk");
    }

    let taken_back = ExclusionChange::RemoveSubfolder {
        root_id: root_id(&engine),
        subfolder: "Archive".to_owned(),
    };
    change(&engine, &taken_back);
    assert_eq!(indexed(&engine), files[..3]);
    change(&engine, &patterns(&[]));
    assert_eq!(indexed(&engine), files);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R70: from the stored paths, so the disk need not be there.
#[test]
fn an_interrupted_exclusion_is_finished_at_the_next_start() -> TestResult {
    let world = World::new("interrupted", &["Archive/a.txt", "b.txt"])?;
    world.save("[]", &[])?;
    let engine = world.open()?;
    assert_eq!(indexed(&engine), ["Archive/a.txt", "b.txt"]);
    engine.shutdown()?;
    // The list is saved and its sweep never ran.
    world.save("[]", &["Archive"])?;
    world.set("index.exclusions_sweep_pending", "1")?;
    rename_on_disk(&world.dir.join("corpus"), &world.dir.join("unplugged"))?;
    let engine = world.open()?;
    assert_eq!(indexed(&engine), ["b.txt"]);
    engine.shutdown()?;
    assert_eq!(
        world.setting("index.exclusions_sweep_pending")?.as_deref(),
        Some("0")
    );
    Ok(())
}

// SPEC-0007-R33: the disk is full right after a change was saved. What the change
// takes out or lets in follows when there is room, also out of a folder that is away.
#[test]
fn a_saved_change_is_finished_when_there_is_room() -> TestResult {
    type Change = fn(&World, &Engine) -> TestResult;
    let exclude: Change = |world, engine| {
        let saved = engine.set_exclusions(&world.subfolder(engine, "Archive"))?;
        assert_eq!(saved.refused, []);
        Ok(())
    };
    let code: Change = |_, engine| {
        engine.set_code_indexing(!engine.code_indexing())?;
        Ok(())
    };
    let (all, no_code) = (
        ["Archive/a.txt", "b.txt", "c.rs"],
        ["Archive/a.txt", "b.txt"],
    );
    // How many commits save the change, and what is indexed before and after it.
    for (what, code_first, change, saves, away, before, after) in [
        (
            "exclusion",
            true,
            exclude,
            2,
            false,
            &all[..],
            &["b.txt", "c.rs"][..],
        ),
        (
            "exclusion in a folder that is away",
            true,
            exclude,
            2,
            true,
            &all[..],
            &["b.txt", "c.rs"][..],
        ),
        ("code off", true, code, 1, false, &all[..], &no_code[..]),
        ("code on", false, code, 1, false, &no_code[..], &all[..]),
    ] {
        let world = World::new("no-room", &all)?;
        world.save("[]", &[])?;
        world.set("index.code_indexing", if code_first { "1" } else { "0" })?;
        let volume = Volume::new();
        let stand_ins = StandIns {
            volume: Some((Arc::new(volume.clone()), volume.hooks())),
            ..StandIns::default()
        };
        let events = Arc::new(NoopEvents);
        let engine = Engine::open_with_stand_ins_for_test(config(&world.dir), events, stand_ins)?;
        let _ = engine.index_control().wait_for_reconcile(PATIENCE);
        settle(&engine);
        assert_eq!(indexed(&engine), before, "{what}");
        // No commit of the start is still to come.
        let _ = engine.store_commit_seq_for_test();

        volume.fill_after(saves);
        change(&world, &engine).map_err(|error| format!("{what}: {error}"))?;
        let paused = || {
            engine
                .index_control()
                .status()
                .lanes
                .map(|lane| lane.paused)
        };
        let full = Some(PauseReason::DiskFull);
        assert!(wait_until(|| paused() == [full, full, None]), "{what}");
        assert_eq!(indexed(&engine), before, "{what}: the disk took nothing");
        if away {
            std::fs::rename(world.dir.join("corpus"), world.dir.join("unplugged"))?;
        }

        volume.make_room();
        // The end of a search wakes the lanes, which look at the disk.
        engine.search(&SearchRequest {
            query: "budget".into(),
            limit: None,
            utc_offset_minutes: None,
            typing: false,
        })?;
        assert!(
            wait_until(|| indexed(&engine) == after),
            "{what}: {:?}",
            indexed(&engine)
        );
        assert_eq!(paused(), [None; 3], "{what}");
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0007-R70
#[test]
fn the_preview_counts_what_the_change_removes() -> TestResult {
    let world = World::new("preview", &["keep.txt", "Archive/notes.md"])?;
    for n in 0..12 {
        world.write(&format!("Archive/{n:02}.txt"))?;
    }
    world.save(&json(&["*.md"]), &[])?;
    let engine = world.open()?;
    // On the disk but not in the index, so it does not count.
    world.write("Archive/unknown.txt")?;
    let before = indexed(&engine);
    let preview = engine.preview_exclusions(&world.subfolder(&engine, "Archive"))?;
    assert_eq!(preview.files, 12);
    assert_eq!(preview.examples.len(), 10);
    assert!(preview.examples[0].ends_with(Path::new("Archive").join("00.txt")));
    assert_eq!(preview.refused, []);
    let preview = engine.preview_exclusions(&patterns(&["*.md", "/keep.*"]))?;
    assert_eq!((preview.files, preview.examples.len()), (1, 1));
    // Nothing was saved, and nothing left.
    assert_eq!(engine.exclusions()?.patterns, ["*.md"]);
    assert_eq!(indexed(&engine), before);
    change(&engine, &world.subfolder(&engine, "Archive"));
    assert_eq!(indexed(&engine), ["keep.txt"]);
    let again = engine.preview_exclusions(&world.subfolder(&engine, "Archive"))?;
    assert_eq!(again.files, 0);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R69: a change with a refused entry saves nothing of it.
#[test]
fn a_refused_change_saves_nothing() -> TestResult {
    let world = World::new("refused", &["Archive/a.txt"])?;
    std::fs::create_dir_all(world.dir.join("corpus-2"))?;
    world.save(&json(&["*.md"]), &[])?;
    let engine = world.open()?;
    let outside = ExclusionChange::AddSubfolder {
        root_id: root_id(&engine),
        path: world.dir.join("corpus-2"),
    };
    let itself = ExclusionChange::AddSubfolder {
        root_id: root_id(&engine),
        path: world.dir.join("corpus"),
    };
    for (change, reason) in [
        (patterns(&["*.txt", "*"]), ExclusionRefusal::NoLetterOrDigit),
        (outside, ExclusionRefusal::OutsideFolder),
        (itself, ExclusionRefusal::FolderItself),
    ] {
        let preview = engine.preview_exclusions(&change)?;
        assert_eq!((preview.files, preview.refused.len()), (0, 1));
        assert_eq!(preview.refused[0].reason, reason);
        let saved = engine.set_exclusions(&change)?;
        assert_eq!(saved.refused, preview.refused);
        assert_eq!(saved.exclusions.patterns, ["*.md"]);
        assert_eq!(saved.exclusions.folders[0].subfolders, Vec::<String>::new());
    }
    settle(&engine);
    assert_eq!(indexed(&engine), ["Archive/a.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R70: both folders cover the file, and only one leaves it out.
#[test]
fn an_overlapping_folder_keeps_the_files_it_still_wants() -> TestResult {
    let world = World::new("overlap", &["Archive/a.txt", "b.txt"])?;
    world.save("[]", &[])?;
    let engine = world.open()?;
    let inner = engine.add_root(&world.path("Archive"))?;
    engine.set_root_watching(&inner.id, false)?;
    let outer = engine
        .list_roots()?
        .into_iter()
        .find(|root| root.id != inner.id)
        .unwrap();
    let exclude = ExclusionChange::AddSubfolder {
        root_id: outer.id.clone(),
        path: world.path("Archive"),
    };
    change(&engine, &exclude);
    assert_eq!(engine.known_paths_for_test(&outer.id)?, ["b.txt"]);
    assert_eq!(engine.known_paths_for_test(&inner.id)?, ["a.txt"]);
    engine.shutdown()?;
    Ok(())
}
