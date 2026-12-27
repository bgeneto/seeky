//! The index of a person, for `desk-check` and `blind` (SPEC-0003-R46 to R48):
//! they search a scratch copy of it, as the application does, and never write
//! to it.

use crate::engine::EngineAdapter;
use crate::environment::RunConfig;
use crate::perf::add_stage;
use crate::perf::suites::StageSample;
use crate::{Failure, Result};
use seeky_engine::{
    Engine, IndexedFile, RankingConfig, RootCoverage, SearchOptions, SearchOutcome, SearchRequest,
    SearchResponse, SearchSessionOptions,
};
use seeky_eval::IndexReaders;
use std::collections::BTreeSet;
use std::io::{ErrorKind, Write};
use std::ops::ControlFlow;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::prelude::*;

/// The identifier of the application, as its `tauri.conf.json` has it. It
/// names the data folder that the application uses.
pub const APP_IDENTIFIER: &str = "ai.seeky.desktop";
/// The number of results that the application asks for
/// (`apps/desktop/src/search/resultLimit.ts`).
pub const SEARCH_LIMIT: usize = 24;
/// A text for the first search of a run with a model. It is no question of the
/// index.
const PROBE: &str = "the report of the last meeting";
/// How long a run waits until the store has counted its vectors.
const COUNT_LIMIT: Duration = Duration::from_secs(600);
/// The folder of the copy, inside the folder of the output.
pub const SCRATCH_NAME: &str = "scratch-index";

/// What an open engine reads from a data folder: the database with its log,
/// the indexes beside it, and the measured speed of the providers, on which
/// `auto` chooses. No log, no cache of a runtime, and no model.
const DATABASE: &str = "seeky.db";
const DATABASE_LOGS: [&str; 2] = ["seeky.db-wal", "seeky.db-shm"];
const INDEXES: &str = "index";
const MEASUREMENTS: &str = "cache/providers/measurements.json";

/// A copy of an index, and the engine that searches it. Dropping it shuts the
/// engine down and then deletes the copy, also after an error or a panic.
pub struct ScratchIndex {
    folder: PathBuf,
    engine: Option<EngineAdapter>,
}

impl ScratchIndex {
    /// Copy the index in `index` to a folder of its own inside `output`. A
    /// copy that a stopped run left there is deleted first. `index` is only
    /// read.
    ///
    /// # Errors
    ///
    /// `LIVE_INDEX`, `INSIDE_REPOSITORY`, a folder without an index, an output
    /// that overlaps the index, and a copy that fails.
    pub fn copy(index: &Path, output: &Path) -> Result<Self> {
        Self::copy_of(index, "--index", output)
    }

    /// [`ScratchIndex::copy`] of the index that `flag` names. All copies of an
    /// output use one folder, so one is closed before the next is made.
    pub(crate) fn copy_of(index: &Path, flag: &str, output: &Path) -> Result<Self> {
        let (source, folder) = check_copy(index, flag, output)?;
        remove(&folder)?;
        // From here on, `Drop` deletes what a failed copy leaves.
        let scratch = Self {
            folder,
            engine: None,
        };
        std::fs::create_dir_all(&scratch.folder).map_err(copy_failure)?;
        copy_file(&source.join(DATABASE), &scratch.folder.join(DATABASE))?;
        for name in DATABASE_LOGS.into_iter().chain([MEASUREMENTS]) {
            let file = source.join(name);
            if file.is_file() {
                copy_file(&file, &scratch.folder.join(name))?;
            }
        }
        let indexes = source.join(INDEXES);
        if indexes.is_dir() {
            copy_folder(&indexes, &scratch.folder.join(INDEXES))?;
        }
        Ok(scratch)
    }

    /// Open the engine of the copy. It searches, and starts no background
    /// work, so it reads no file of the indexed folders. It lives in this
    /// value, which shuts it down before it deletes the copy.
    ///
    /// # Errors
    ///
    /// `LOG_ACTIVE`, and an engine that does not open.
    pub fn open(&mut self, config: &RunConfig) -> Result<&EngineAdapter> {
        silence_logs()?;
        self.shut_down()?;
        let engine = EngineAdapter::open_for_measurement(&self.folder, config)
            .map_err(|failure| unsaid("the copy of the index did not open", failure))?;
        Ok(self.engine.insert(engine))
    }

    /// Shut the engine down and delete the copy, and say when that fails.
    ///
    /// # Errors
    ///
    /// An engine that does not shut down, and a folder that stays.
    pub fn close(mut self) -> Result<()> {
        self.discard()
    }

    fn shut_down(&mut self) -> Result<()> {
        self.engine
            .take()
            .map_or(Ok(()), EngineAdapter::shutdown)
            .map_err(|failure| unsaid("the engine of the copy did not shut down", failure))
    }

    fn discard(&mut self) -> Result<()> {
        let shut_down = self.shut_down();
        let removed = remove(&self.folder);
        shut_down.and(removed)
    }
}

impl Drop for ScratchIndex {
    fn drop(&mut self) {
        if let Err(failure) = self.discard() {
            // `close` returns this; here there is nobody to return it to. The
            // next run with the same output deletes the leftover.
            let _ = writeln!(std::io::stderr(), "seeky-bench: {}", failure.message);
        }
    }
}

/// Refuse what [`ScratchIndex::copy`] refuses, and give the folder of the
/// index and that of its copy. Nothing is written.
pub(crate) fn check_copy(index: &Path, flag: &str, output: &Path) -> Result<(PathBuf, PathBuf)> {
    refuse_live_folder(index, flag)?;
    refuse_live_folder(output, "--output")?;
    refuse_repository(output, "--output")?;
    let source = resolve(index, flag)?;
    if !source.join(DATABASE).is_file() {
        return Err(Failure::usage(format!(
            "{flag} holds no index: there is no database in it"
        )));
    }
    let folder = resolve(output, "--output")?.join(SCRATCH_NAME);
    // The copy is deleted, and so is a leftover: neither may be the index.
    if holds(&source, &folder) || holds(&folder, &source) {
        return Err(Failure::usage(format!(
            "--output must not be inside {flag}, and {flag} not inside its scratch folder"
        )));
    }
    Ok((source, folder))
}

/// To read the files of an index, which needs no model. The ranking that is
/// saved in the index does not apply: it can ask for a reranker.
pub(crate) fn reading() -> RunConfig {
    RunConfig {
        name: "read".to_string(),
        backend: "cpu".to_string(),
        semantic: false,
        measured_auto: false,
        ranking: Some(RankingConfig::default()),
    }
}

/// The search of the application: its model, the settings that are saved in
/// the index, and the ranking that ships.
pub(crate) fn application() -> RunConfig {
    RunConfig {
        name: "app".to_string(),
        backend: "auto".to_string(),
        semantic: true,
        measured_auto: false,
        ranking: None,
    }
}

/// A run with a model measures the application only when each passage has a
/// vector and the model of the run made them.
pub(crate) fn require_vectors(adapter: &EngineAdapter) -> Result<()> {
    let engine = adapter.engine();
    let unreadable = |_| Failure::engine("cannot count the vectors of the copy");
    let passages = engine.status().map_err(unreadable)?.counts.chunks;
    if passages == 0 {
        return Ok(());
    }
    let started = Instant::now();
    let roots = loop {
        let roots = engine.semantic_coverage().map_err(unreadable)?;
        if !roots.iter().any(|root| root.counting) {
            break roots;
        }
        if started.elapsed() > COUNT_LIMIT {
            return Err(Failure::engine(
                "INDEX_INCOMPATIBLE: the store has not finished to count its vectors",
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let passages = u64::try_from(passages).unwrap_or_default();
    if let Some((embedded, owed)) = missing_vectors(passages, &roots) {
        return Err(Failure::engine(format!(
            "INDEX_INCOMPATIBLE: {embedded} of {owed} passages of the index have vectors, and a \
             run with a model needs all of them; copy an index with all its vectors, or name a \
             --config with `\"semantic\": false`"
        )));
    }
    if engine.ranking_config().candidate.dense == 0 {
        return Ok(());
    }
    if search(adapter, PROBE)?.response.semantic_used {
        return Ok(());
    }
    let embedded: u64 = roots.iter().map(|root| root.passages_embedded).sum();
    Err(Failure::engine(format!(
        "INDEX_INCOMPATIBLE: no query vector fits the {embedded} vectors of the index: the model \
         of this run did not make them, or no model is loaded (SEEKY_MODEL_DIR, SEEKY_ORT_LIB)"
    )))
}

/// The passages with a vector, and those that owe one, where one is missing. A
/// file can leave passages without a vector on purpose; they are not owed.
/// `passages` are all of the index.
fn missing_vectors(passages: u64, roots: &[RootCoverage]) -> Option<(u64, u64)> {
    let embedded: u64 = roots.iter().map(|root| root.passages_embedded).sum();
    if roots.iter().any(|root| root.generation_id.is_none()) {
        return Some((embedded, passages));
    }
    let owed: u64 = roots.iter().map(|root| root.passages_total).sum();
    (embedded < owed).then_some((embedded, owed))
}

/// One search, as the application makes it.
pub(crate) fn search(adapter: &EngineAdapter, query: &str) -> Result<SearchOutcome> {
    adapter
        .final_list(&request(query), SearchOptions::default())
        .map_err(|failure| unsaid("a search in the copy failed", failure))
}

/// [`search`] with what it took: the finished list, the time of each stage
/// over all lists, that of the embedding of the query, and the milliseconds
/// from the submission of the query to the finished list.
pub(crate) fn timed_search(
    adapter: &EngineAdapter,
    query: &str,
) -> Result<(SearchResponse, Vec<StageSample>, Option<u64>, f64)> {
    let options = SearchSessionOptions {
        search: SearchOptions {
            telemetry: true,
            ..SearchOptions::default()
        },
        ..SearchSessionOptions::default()
    };
    let request = request(query);
    let (mut list, mut stages, mut embedding_ns) = (None, Vec::new(), None);
    let mut ms = 0.0;
    let started = Instant::now();
    adapter
        .run_session(&request, &options, |update| {
            // The last list is the finished one.
            ms = started.elapsed().as_secs_f64() * 1_000.0;
            if let Some(telemetry) = &update.telemetry {
                for stage in &telemetry.stages {
                    add_stage(&mut stages, stage.stage, stage.duration_ns);
                }
                let embedding = telemetry.query_embedding.as_ref();
                embedding_ns = embedding_ns.or(embedding.map(|timing| timing.duration_ns));
            }
            list = Some(update.response);
            Ok(())
        })
        .map_err(|failure| unsaid("a search in the copy failed", failure))?;
    let list = list.ok_or_else(|| Failure::engine("a search in the copy gave no list"))?;
    Ok((list, stages, embedding_ns, ms))
}

fn request(query: &str) -> SearchRequest {
    SearchRequest {
        query: query.to_string(),
        limit: Some(SEARCH_LIMIT),
        utc_offset_minutes: None,
        typing: false,
    }
}

/// What an index has read (SPEC-0003-R43). The application does not record the
/// readers of its index, so its saved setting and its files have to show them.
///
/// # Errors
///
/// An index whose files cannot be read.
pub(crate) fn readers(engine: &Engine) -> Result<IndexReaders> {
    let mut seen = ReadersSeen::default();
    engine
        .visit_indexed_files(&mut |file| {
            seen.note(&file);
            ControlFlow::Continue(())
        })
        .map_err(|_| Failure::engine("the files of the index cannot be read"))?;
    Ok(seen.readers(engine.image_ocr()))
}

/// What the files of an index show of its readers, one file at a time.
#[derive(Default)]
pub(crate) struct ReadersSeen {
    pdf: bool,
    ocr: bool,
    recognizers: BTreeSet<String>,
}

impl ReadersSeen {
    /// Add what one file of an index shows.
    pub(crate) fn note(&mut self, file: &IndexedFile) {
        self.pdf |= file.extension == "pdf" && !file.passages.is_empty();
        self.ocr |= file.recognized;
        if let Some(recognizer) = &file.recognizer
            && !self.recognizers.contains(recognizer)
        {
            self.recognizers.insert(recognizer.clone());
        }
    }

    /// The readers of an index of these files, with `images` when its
    /// pictures are indexed.
    pub(crate) fn readers(&self, images: bool) -> IndexReaders {
        IndexReaders {
            pdf: self.pdf,
            ocr: self.ocr,
            images,
            recognizer: (!self.recognizers.is_empty()).then(|| {
                let names: Vec<_> = self.recognizers.iter().map(String::as_str).collect();
                names.join(", ")
            }),
        }
    }
}

/// A failure of the engine without its words, which can name a file. The
/// refusals of the harness, and the name of a stale set, keep theirs.
pub(crate) fn unsaid(what: &str, failure: Failure) -> Failure {
    if failure.code != Failure::engine("").code
        || failure.message.starts_with("DERIVED_SET_STALE")
        || failure.message.starts_with(crate::engine::INDEX_UNANSWERED)
    {
        return failure;
    }
    Failure::engine(format!(
        "{what}; the words of the engine are not shown, since they can name a file"
    ))
}

type PanicHook = Box<dyn Fn(&PanicHookInfo<'_>) + Sync + Send>;

/// While this lives, a panic says where it was and not what it said: its text
/// can quote what it worked on.
pub(crate) struct QuietPanics(Option<PanicHook>);

impl QuietPanics {
    pub(crate) fn set() -> Self {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(|panic| {
            let place = panic
                .location()
                .map(|at| format!("{}:{}", at.file(), at.line()))
                .unwrap_or_default();
            let _ = writeln!(
                std::io::stderr(),
                "seeky-bench: internal error at {place}; its text is left out"
            );
        }));
        Self(Some(before))
    }
}

impl Drop for QuietPanics {
    fn drop(&mut self) {
        // A panicking thread cannot set the hook, and the process is ending.
        if !std::thread::panicking()
            && let Some(before) = self.0.take()
        {
            std::panic::set_hook(before);
        }
    }
}

/// Refuse the data folder that the application uses for this user, a parent of
/// it, and a folder inside it. Links are followed. A data folder that does not
/// exist refuses nothing.
///
/// # Errors
///
/// `LIVE_INDEX`.
pub fn refuse_live_index(index: &Path) -> Result<()> {
    refuse_live_folder(index, "--index")
}

pub(crate) fn refuse_live_folder(path: &Path, flag: &str) -> Result<()> {
    let path = resolve(path, flag)?;
    for data in application_data_folders() {
        let data = match data.canonicalize() {
            Ok(data) => data,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(Failure::usage(format!(
                    "LIVE_INDEX: cannot tell whether {flag} is the data folder of the \
                     application: {}",
                    error.kind()
                )));
            }
        };
        if holds(&data, &path) || holds(&path, &data) {
            return Err(Failure::usage(format!(
                "LIVE_INDEX: {flag} must not be the data folder that the application uses, a \
                 parent of it, or inside it; copy that folder while the application is closed, \
                 and name the copy"
            )));
        }
    }
    Ok(())
}

/// Where the application may keep its data for this user, as Tauri's
/// `app_data_dir` and the shell's logging find it.
fn application_data_folders() -> impl Iterator<Item = PathBuf> {
    let variable = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    // Two places where the system can have it, so that a changed variable
    // does not open the usual one.
    let folders = if cfg!(windows) {
        [
            variable("APPDATA"),
            variable("USERPROFILE").map(|home| home.join("AppData").join("Roaming")),
        ]
    } else if cfg!(target_os = "macos") {
        [
            variable("HOME").map(|home| home.join("Library").join("Application Support")),
            None,
        ]
    } else {
        [
            variable("XDG_DATA_HOME"),
            variable("HOME").map(|home| home.join(".local").join("share")),
        ]
    };
    folders
        .into_iter()
        .flatten()
        .map(|folder| folder.join(APP_IDENTIFIER))
}

/// Refuse a path that is in a Git repository: the path, or its nearest folder
/// that exists, holds or is below a folder or file with the name `.git`.
/// `what` is the flag that names the path.
///
/// # Errors
///
/// `INSIDE_REPOSITORY`.
pub fn refuse_repository(path: &Path, what: &str) -> Result<()> {
    let path = resolve(path, what)?;
    if path
        .ancestors()
        .any(|folder| folder.join(".git").symlink_metadata().is_ok())
    {
        return Err(Failure::usage(format!(
            "INSIDE_REPOSITORY: {what} must not be inside a Git repository: it holds data of a \
             person"
        )));
    }
    Ok(())
}

/// `path` as an absolute path with the links of its existing part followed.
fn resolve(path: &Path, flag: &str) -> Result<PathBuf> {
    let failure =
        |error: std::io::Error| Failure::usage(format!("cannot resolve {flag}: {}", error.kind()));
    let path = std::path::absolute(path).map_err(failure)?;
    let Some(existing) = path.ancestors().find(|folder| folder.exists()) else {
        return Ok(path);
    };
    let rest = path.strip_prefix(existing).unwrap_or(Path::new(""));
    let mut resolved = existing.canonicalize().map_err(failure)?;
    resolved.extend(rest.components());
    Ok(resolved)
}

/// Whether `lower` is `upper` or is inside it.
fn holds(upper: &Path, lower: &Path) -> bool {
    lower.ancestors().any(|folder| same(folder, upper))
}

/// Two canonical paths name one folder. A volume can ignore case (macOS), so
/// Unix compares the files themselves.
fn same(left: &Path, right: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(left), Ok(right)) = (left.metadata(), right.metadata()) {
            return (left.dev(), left.ino()) == (right.dev(), right.ino());
        }
    }
    left == right
}

fn remove(folder: &Path) -> Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Failure::engine(format!(
            "cannot delete the scratch copy of the index in --output: {}",
            error.kind()
        ))),
        _ => Ok(()),
    }
}

#[allow(clippy::needless_pass_by_value)] // used as a `map_err` adapter
fn copy_failure(error: std::io::Error) -> Failure {
    Failure::engine(format!("cannot copy the index: {}", error.kind()))
}

/// Copy the content only: a read-only mark of the source must not stop the
/// engine of the copy, or its deletion.
fn copy_file(from: &Path, to: &Path) -> Result<()> {
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder).map_err(copy_failure)?;
    }
    let mut source = std::fs::File::open(from).map_err(copy_failure)?;
    let mut target = std::fs::File::create(to).map_err(copy_failure)?;
    std::io::copy(&mut source, &mut target).map_err(copy_failure)?;
    Ok(())
}

/// Copy the files and folders below `from`. An index has no links; one is not
/// followed.
fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).map_err(copy_failure)?;
    for entry in std::fs::read_dir(from).map_err(copy_failure)? {
        let entry = entry.map_err(copy_failure)?;
        let kind = entry.file_type().map_err(copy_failure)?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else if kind.is_file() {
            copy_file(&entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Make sure that no log takes a line of the engine while the index of a
/// person is open: a line can hold a path or a text. The process gets a log
/// that drops everything, so none can be turned on later. When a log is
/// already on, its output is unknown, and the index is not opened.
fn silence_logs() -> Result<()> {
    static SILENT: OnceLock<bool> = OnceLock::new();
    let silent = *SILENT.get_or_init(|| {
        tracing_subscriber::registry()
            .with(LevelFilter::OFF)
            .try_init()
            .is_ok()
    });
    if silent {
        return Ok(());
    }
    Err(Failure::usage(
        "LOG_ACTIVE: a log is on in this process, and a private index must not be logged; run \
         without SEEKY_BENCH_INDEX_TRACE",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SPEC-0003-R43
    #[test]
    fn the_files_of_an_index_show_what_it_has_read() {
        let file = |extension: &str, recognizer: Option<&str>, passages: &[&str]| IndexedFile {
            file_id: 1,
            document_id: "document".to_string(),
            root: "root".to_string(),
            relative_path: format!("file.{extension}"),
            root_name: "root".to_string(),
            extension: extension.to_string(),
            bytes: 1,
            language: None,
            recognized: recognizer.is_some(),
            recognizer: recognizer.map(ToString::to_string),
            passages: passages.iter().map(ToString::to_string).collect(),
        };
        let shown = |files: &[IndexedFile]| {
            let mut seen = ReadersSeen::default();
            for file in files {
                seen.note(file);
            }
            let readers = seen.readers(false);
            (readers.pdf, readers.ocr, readers.recognizer)
        };
        let named = |names: &str| Some(names.to_string());

        // A PDF file without text, and other formats, show nothing.
        let plain = [file("txt", None, &["text"]), file("pdf", None, &[])];
        assert_eq!(shown(&plain), (false, false, None));
        assert_eq!(shown(&[file("pdf", None, &["text"])]), (true, false, None));
        assert_eq!(
            shown(&[file("png", Some("b@1/1"), &["text"])]),
            (false, true, named("b@1/1"))
        );
        // Each recognizer once, in one order, whatever the order of the files.
        let two = [
            file("pdf", Some("b@1/1"), &["text"]),
            file("png", Some("a@2/1"), &["text"]),
            file("png", Some("b@1/1"), &["text"]),
        ];
        assert_eq!(shown(&two), (true, true, named("a@2/1, b@1/1")));
        assert!(ReadersSeen::default().readers(true).images);
    }

    #[test]
    fn a_passage_without_a_vector_is_missing_unless_it_is_left_out_on_purpose() {
        let root =
            |generation, total, embedded| RootCoverage::new("r", generation, total, embedded);

        // 12 passages, of which 2 are left out on purpose.
        assert_eq!(missing_vectors(12, &[root(Some(1), 10, 10)]), None);
        assert_eq!(
            missing_vectors(12, &[root(Some(1), 8, 8), root(Some(1), 4, 3)]),
            Some((11, 12))
        );
        // No vectors at all: each passage owes one.
        assert_eq!(missing_vectors(12, &[root(None, 0, 0)]), Some((0, 12)));
    }

    const PANIC_CHILD: &str = "SEEKY_TEST_QUIET_PANIC";

    #[test]
    fn a_panic_does_not_say_its_text() {
        let child = std::process::Command::new(std::env::current_exe().expect("this test"))
            .args([
                "--exact",
                "private_index::tests::panicking_child",
                "--nocapture",
            ])
            .env(PANIC_CHILD, "1")
            .output()
            .expect("the child");
        let stderr = String::from_utf8_lossy(&child.stderr);
        let stdout = String::from_utf8_lossy(&child.stdout);

        assert!(stderr.contains("internal error at"), "{stderr}");
        assert!(!stderr.contains("zyzzyva"), "{stderr}");
        assert!(!stdout.contains("zyzzyva"), "{stdout}");
    }

    /// The body of `a_panic_does_not_say_its_text`, in the process that it
    /// starts. It does nothing in the usual run.
    #[test]
    fn panicking_child() {
        if std::env::var_os(PANIC_CHILD).is_none() {
            return;
        }
        let _quiet = QuietPanics::set();
        let caught = std::panic::catch_unwind(|| panic!("zyzzyva"));
        assert!(caught.is_err());
    }
}
