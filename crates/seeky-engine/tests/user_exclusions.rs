//! What the user excludes stays out of the index by every way in (ADR-0101,
//! SPEC-0007-R69, R70).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, TestResult, config};
use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractedDocument,
    ExtractionService, HealthIssueKind, ReindexScope, RelPath,
};
use seeky_engine::{Engine, TestWatchEvent};
use seeky_store::{SavedList, Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

/// The product's extraction, counting the files it is given.
struct Counting {
    inner: seeky_extract::InProcessExtraction,
    files: AtomicUsize,
}

impl ExtractionService for Counting {
    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        self.files.fetch_add(1, Ordering::SeqCst);
        self.inner.extract(input, limits, cancel)
    }

    fn recipe_version(&self, format: DocumentFormat) -> Option<u32> {
        self.inner.recipe_version(format)
    }
}

/// One added folder whose exclusions are written while no engine runs.
struct World {
    dir: TestDir,
    reads: Arc<Counting>,
}

fn json(entries: &[&str]) -> String {
    let entries: Vec<String> = entries.iter().map(|text| (*text).to_owned()).collect();
    SavedList::to_saved(&entries)
}

impl World {
    fn new(name: &str, files: &[&str]) -> Outcome<Self> {
        let dir = TestDir::new(name)?;
        std::fs::create_dir_all(dir.join("corpus"))?;
        let world = Self {
            dir,
            reads: Arc::new(Counting {
                inner: seeky_extract::InProcessExtraction::new(),
                files: AtomicUsize::new(0),
            }),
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
            .fold(self.dir.join("corpus"), |path, name| path.join(name))
    }

    /// Add the folder and save both lists while no engine runs. No watcher of
    /// the system is wanted: each test hands over its own changes.
    fn save(&self, patterns: &str, subfolders: &[&str]) -> TestResult {
        let data_dir = config(&self.dir).data_dir;
        let store = Store::open(
            StoreConfig::new(data_dir.clone()),
            Arc::new(VolumeDiskSpace::new(data_dir)),
        )?;
        let path = std::fs::canonicalize(self.dir.join("corpus"))?;
        let path = path.to_string_lossy().into_owned();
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
        submit(WriteCommand::Settings(vec![(
            "index.exclude_patterns".to_owned(),
            patterns.to_owned(),
        )]))?;
        store.shutdown()?;
        Ok(())
    }

    fn open(&self) -> Outcome<Engine> {
        let engine = Engine::open_lexical_with_extraction_for_test(
            config(&self.dir),
            Arc::new(NoopEvents),
            self.reads.clone(),
        )?;
        let _ = engine.index_control().wait_for_reconcile(PATIENCE);
        settle(&engine);
        Ok(engine)
    }
}

fn root_id(engine: &Engine) -> String {
    engine.list_roots().unwrap().remove(0).id
}

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    false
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
    std::fs::rename(from, to)?;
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
    assert_eq!(world.reads.files.load(Ordering::SeqCst), 2, "files read");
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
    let reads = world.reads.files.load(Ordering::SeqCst);
    let commits = engine.store_commit_seq_for_test();
    let events = (0..CHANGES)
        .map(|n| TestWatchEvent::Modify(world.path(&format!("Build/{}/out {n}.txt", n % 50))))
        .collect();
    watch(&engine, events);
    assert_eq!(world.reads.files.load(Ordering::SeqCst), reads);
    assert_eq!(engine.store_commit_seq_for_test(), commits, "no job at all");
    assert_eq!(indexed(&engine), ["keep.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R70
#[test]
fn an_unreadable_list_stops_new_files_and_keeps_the_index() -> TestResult {
    // The patterns hold for every folder, a list of subfolders for its own.
    for (name, patterns, subfolders) in [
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

        world.save(patterns, subfolders)?;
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
        let reads = world.reads.files.load(Ordering::SeqCst);
        let corpus = world.dir.join("corpus");
        assert!(engine.index_path(&corpus).is_err(), "{name}");
        // The other folders are still indexed, so this one is only left out.
        engine.index_control().reindex(ReindexScope::All)?.wait();
        watch(&engine, vec![TestWatchEvent::Modify(world.path("new.txt"))]);
        assert_eq!(indexed(&engine), before, "{name}");
        assert_eq!(world.reads.files.load(Ordering::SeqCst), reads, "{name}");

        // What is gone leaves the index all the same.
        std::fs::remove_file(world.path("b.txt"))?;
        watch(&engine, vec![TestWatchEvent::Remove(world.path("b.txt"))]);
        rename(&engine, &world.path("d"), &world.path("e"))?;
        assert_eq!(indexed(&engine), ["a.txt"], "{name}");
        engine.shutdown()?;
    }
    Ok(())
}
