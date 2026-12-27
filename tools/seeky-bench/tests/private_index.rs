//! SPEC-0003 R48: `desk-check` and `blind` handle the index of a person. They
//! search a scratch copy, never write to the index, never open the one that the
//! application uses, and write nothing into a repository. Every index here is
//! synthetic.

#![allow(clippy::unwrap_used)]

use seeky_bench::Failure;
use seeky_bench::environment::RunConfig;
use seeky_bench::private_index::{
    APP_IDENTIFIER, SCRATCH_NAME, ScratchIndex, refuse_live_index, refuse_repository,
};
use seeky_engine::{
    Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress, SearchOptions, SearchRequest,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}

    fn index_health(&self, _health: &IndexHealth) {}
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn lexical() -> RunConfig {
    RunConfig {
        name: "private".to_string(),
        backend: "cpu".to_string(),
        semantic: false,
        measured_auto: false,
        ranking: None,
    }
}

/// An engine that has indexed two files of `work` into `data`, still open.
fn indexed(work: &Path, data: &Path) -> Engine {
    write(
        &work.join("corpus/lease.txt"),
        "The lease of the house runs for twelve months.",
    );
    write(
        &work.join("corpus/garden.txt"),
        "Notes about the garden and the roof of the house.",
    );
    let config = EngineConfig {
        data_dir: data.to_path_buf(),
        resource_dir: None,
    };
    let engine = Engine::open_without_model(config, Arc::new(NoopEvents)).unwrap();
    engine.index_path(&work.join("corpus")).unwrap();
    engine
}

/// The data folder of a closed index.
fn index(work: &Path) -> PathBuf {
    let data = work.join("data");
    index_at(work, &data);
    data
}

/// A closed index in `data`. Made in its place: Windows refuses to move a
/// folder while any program, such as a virus scanner, reads a file in it.
fn index_at(work: &Path, data: &Path) {
    indexed(work, data).shutdown_and_wait().unwrap();
}

/// The hash of every file below `folder`, by its path.
fn tree(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        for entry in std::fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files.insert(path.clone(), Vec::new());
                folders.push(path);
            } else {
                let hash = Sha256::digest(std::fs::read(&path).unwrap()).to_vec();
                files.insert(path, hash);
            }
        }
    }
    files
}

fn search(scratch: &mut ScratchIndex, query: &str) -> usize {
    let engine = scratch.open(&lexical()).unwrap();
    engine.wait_for_derived_sets().unwrap();
    let request = SearchRequest {
        query: query.to_string(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    };
    let list = engine
        .final_list(&request, SearchOptions::default())
        .unwrap();
    list.response.hits.len()
}

fn refused(result: Result<impl Sized, Failure>, code: &str, hidden: &Path) {
    let failure = result.err().unwrap_or_else(|| panic!("{code} expected"));
    assert_eq!(failure.code, 2, "{}", failure.message);
    assert!(failure.message.starts_with(code), "{}", failure.message);
    // The message names the flag and the rule, never the path.
    let folder = hidden.file_name().unwrap().to_str().unwrap();
    assert!(!failure.message.contains(folder), "{}", failure.message);
}

// SPEC-0003-R48
#[test]
fn desk_check_and_blind_do_not_write_to_the_index() {
    let work = tempfile::tempdir().unwrap();
    let data = index(work.path());
    let output = work.path().join("output");
    let before = tree(&data);

    let mut scratch = ScratchIndex::copy(&data, &output).unwrap();
    assert_eq!(search(&mut scratch, "garden"), 1);
    assert_eq!(tree(&data), before, "while the copy is open");
    scratch.close().unwrap();

    assert_eq!(tree(&data), before);
    assert!(!output.join(SCRATCH_NAME).exists());
}

/// What an open reads, the database log included; nothing else of a data
/// folder.
#[test]
fn the_scratch_copy_has_the_files_an_open_reads_and_no_other() {
    let work = tempfile::tempdir().unwrap();
    let data = work.path().join("data");
    let wanted = [
        "seeky.db",
        "seeky.db-wal",
        "seeky.db-shm",
        "index/generations/1/GENERATION.json",
        "index/components/a/segment",
        "cache/providers/measurements.json",
    ];
    let unwanted = [
        "index.lock",
        "log-key",
        "shell-settings.json",
        ".clean-shutdown",
        "cache/ort/compiled",
        "assets/model/weights",
        "quarantine/old.db",
    ];
    for name in wanted.iter().chain(&unwanted) {
        write(&data.join(name), name);
    }
    let output = work.path().join("output");

    let scratch = ScratchIndex::copy(&data, &output).unwrap();

    let folder = output.join(SCRATCH_NAME);
    let mut copied: Vec<String> = tree(&folder)
        .into_keys()
        .filter(|path| path.is_file())
        .map(|path| {
            let name = path.strip_prefix(&folder).unwrap();
            name.to_str().unwrap().replace('\\', "/")
        })
        .collect();
    copied.sort();
    let mut expected = wanted.map(str::to_string);
    expected.sort();
    assert_eq!(copied, expected);
    for name in wanted {
        assert_eq!(std::fs::read_to_string(folder.join(name)).unwrap(), name);
    }
    drop(scratch);
}

// SPEC-0003-R48
#[test]
fn desk_check_and_blind_refuse_the_live_index() {
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../apps/desktop/src-tauri/tauri.conf.json"
    ))
    .unwrap();
    assert_eq!(manifest["identifier"], APP_IDENTIFIER);

    // The folders of this user come from the environment, which only a
    // process of its own may change.
    let home = tempfile::tempdir().unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "live_index_child", "--nocapture"])
        .env(CHILD_HOME, home.path())
        .env("APPDATA", home.path().join("roaming"))
        .env("LOCALAPPDATA", home.path().join("local"))
        .env("USERPROFILE", home.path())
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.path().join("xdg"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && text.contains("1 passed"),
        "{text}{}",
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(home.path().join("checked").exists(), "the child checked");
}

const CHILD_HOME: &str = "SEEKY_TEST_PRIVATE_HOME";

/// The body of `desk_check_and_blind_refuse_the_live_index`, in the process
/// that it starts. It does nothing in the usual run.
#[test]
fn live_index_child() {
    let Some(home) = std::env::var_os(CHILD_HOME).map(PathBuf::from) else {
        return;
    };
    let folder = if cfg!(windows) {
        home.join("roaming")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.join("xdg")
    };
    let data = folder.join(APP_IDENTIFIER);
    let copy = home.join("copy");
    let output = home.join("output");

    // No data folder yet: nothing is refused.
    refuse_live_index(&folder).unwrap();

    index_at(&home.join("work"), &data);
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::create_dir_all(folder.join("another.application")).unwrap();

    for refused_index in [
        data.clone(),
        folder.clone(),
        home.clone(),
        data.join("index"),
        data.join("not-there-yet"),
    ] {
        refused(refuse_live_index(&refused_index), "LIVE_INDEX", &data);
    }
    refused(ScratchIndex::copy(&data, &output), "LIVE_INDEX", &data);
    assert!(!output.exists(), "a refused run creates nothing");

    let link = home.join("link");
    link_folder(&data, &link);
    refused(refuse_live_index(&link), "LIVE_INDEX", &data);

    refuse_live_index(&copy).unwrap();
    refuse_live_index(&folder.join("another.application")).unwrap();
    // The application's folder must not get the copy either.
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join("seeky.db"), "").unwrap();
    refused(
        ScratchIndex::copy(&copy, &data.join("output")),
        "LIVE_INDEX",
        &data,
    );
    assert!(!data.join("output").exists());
    std::fs::write(home.join("checked"), "").unwrap();
}

/// A link to a folder that needs no special right.
fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap()
            .status;
        assert!(status.success(), "a junction");
    }
}

// SPEC-0003-R48
#[test]
fn desk_check_and_blind_refuse_a_repository() {
    let work = tempfile::tempdir().unwrap();
    let data = index(work.path());
    let repository = work.path().join("checkout-of-mine");
    let worktree = work.path().join("worktree");
    write(&repository.join(".git/HEAD"), "ref: refs/heads/main\n");
    write(&worktree.join(".git"), "gitdir: elsewhere\n");
    write(&repository.join("deep/lists.json"), "{}");
    let link = work.path().join("link");
    link_folder(&repository.join("deep"), &link);

    for path in [
        repository.clone(),
        repository.join("deep/lists.json"),
        repository.join("not/there/yet.json"),
        worktree.join("answers.json"),
        link.join("key.json"),
    ] {
        refused(
            refuse_repository(&path, "--lists"),
            "INSIDE_REPOSITORY: --lists",
            &repository,
        );
    }
    refuse_repository(&work.path().join("plain/yet/to/come.json"), "--lists").unwrap();

    let output = repository.join("output");
    refused(
        ScratchIndex::copy(&data, &output),
        "INSIDE_REPOSITORY: --output",
        &repository,
    );
    assert!(!output.exists(), "a refused run creates nothing");
}

/// A run that fails after its engine is open.
fn failing_run(data: &Path, output: &Path) -> Result<(), Failure> {
    let mut scratch = ScratchIndex::copy(data, output)?;
    scratch.open(&lexical())?;
    Err(Failure::report("the run failed"))
}

// SPEC-0003-R48
#[test]
fn the_scratch_copy_is_gone_after_an_error() {
    let work = tempfile::tempdir().unwrap();
    let data = index(work.path());
    let output = work.path().join("output");
    let folder = output.join(SCRATCH_NAME);

    assert_eq!(failing_run(&data, &output).unwrap_err().code, 5);
    assert!(!folder.exists(), "after an error");

    let panic = catch_unwind(AssertUnwindSafe(|| {
        let mut scratch = ScratchIndex::copy(&data, &output).unwrap();
        scratch.open(&lexical()).unwrap();
        assert!(folder.join("seeky.db").is_file());
        panic!("the run panics");
    }));
    assert!(panic.is_err());
    assert!(!folder.exists(), "after a panic");

    // An engine that does not open.
    let broken = work.path().join("broken");
    write(&broken.join("seeky.db"), &"not a database ".repeat(400));
    let mut scratch = ScratchIndex::copy(&broken, &output).unwrap();
    assert!(scratch.open(&lexical()).is_err());
    drop(scratch);
    assert!(!folder.exists(), "after a failed open");

    // A copy that a stopped run left.
    write(&folder.join("index/left-behind"), "of a stopped run");
    let scratch = ScratchIndex::copy(&data, &output).unwrap();
    assert!(!folder.join("index/left-behind").exists());
    assert!(folder.join("seeky.db").is_file());
    drop(scratch);
    assert!(!folder.exists());
}

#[test]
fn a_copy_is_never_made_over_or_inside_the_index() {
    let work = tempfile::tempdir().unwrap();
    // An index where a run would put, and delete, its copy.
    let output = work.path().join("output");
    let data = output.join(SCRATCH_NAME);
    std::fs::create_dir_all(&output).unwrap();
    index_at(work.path(), &data);
    let before = tree(&data);

    assert!(ScratchIndex::copy(&data, &output).is_err());
    assert!(ScratchIndex::copy(&data, &data.join("index")).is_err());
    assert_eq!(tree(&data), before);

    let empty = work.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let failure = ScratchIndex::copy(&empty, &work.path().join("other"))
        .err()
        .expect("a folder without an index");
    assert_eq!(failure.code, 2);
}

#[test]
fn an_open_private_index_leaves_no_log_to_turn_on() {
    use tracing_subscriber::util::SubscriberInitExt;
    let work = tempfile::tempdir().unwrap();
    let data = index(work.path());
    let mut scratch = ScratchIndex::copy(&data, &work.path().join("output")).unwrap();
    scratch.open(&lexical()).unwrap();

    assert!(tracing_subscriber::registry().try_init().is_err());

    // A log that is on already could write anywhere: the index stays closed.
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "logging_child", "--nocapture"])
        .env(CHILD_LOG, work.path())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && text.contains("1 passed"),
        "{text}{}",
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(work.path().join("checked").exists(), "the child checked");
}

const CHILD_LOG: &str = "SEEKY_TEST_PRIVATE_LOG";

/// The second half of `an_open_private_index_leaves_no_log_to_turn_on`, in the
/// process that it starts.
#[test]
fn logging_child() {
    use tracing_subscriber::util::SubscriberInitExt;
    let Some(work) = std::env::var_os(CHILD_LOG).map(PathBuf::from) else {
        return;
    };
    tracing_subscriber::fmt().finish().init();
    let output = work.join("child-output");
    let mut scratch = ScratchIndex::copy(&work.join("data"), &output).unwrap();

    let failure = scratch.open(&lexical()).err().expect("LOG_ACTIVE");

    assert!(
        failure.message.starts_with("LOG_ACTIVE"),
        "{}",
        failure.message
    );
    drop(scratch);
    assert!(!output.join(SCRATCH_NAME).exists());
    std::fs::write(work.join("checked"), "").unwrap();
}
