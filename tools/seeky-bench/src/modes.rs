//! `modes`: how fast one kind of indexing work is with one way to use the
//! threads, how much processor time it takes, and on which kind of core it ran
//! (plan 2026-12-27-economical-and-full-speed-modes, S2.4).
//!
//! The measured work lies between the lines `modes: begin` and `modes: end`,
//! so that a script outside can read the power meters at both. The result names
//! no file, no path, and no text.
//!
//! For `--work engine` the walk of the folder and the rebuild of the sessions
//! after the change of mode are inside the measurement, as a user would see it,
//! so the folder must be large enough for these to weigh little. `--ocr` also
//! reads scans and pictures, and `--stages` says where each thread of the
//! indexing spent the time.
//!
//! Development inputs, read by the harness (never by a release engine):
//! `SEEKY_ORT_LIB`, `SEEKY_WEBGPU_LIB`, `SEEKY_MODEL_DIR`, `SEEKY_OCR_DIR`,
//! and `SEEKY_PDFIUM_DLL`.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use seeky_engine::indexing::DocumentRasterizers;
use seeky_engine::indexing::mode_benchmark::{
    CancelToken, CoreChoice, CpuTopology, ProviderKind, SessionOptions, SystemPlacer,
    ThreadPlacement, ThreadPlacer, ThreadQuality, cpu_topology, load_ocr, load_text,
    speed_test_page,
};
use seeky_engine::{
    ComponentRole, ComponentStatus, Engine, GovernorMode, IndexStatus, IndexerEvent, ReindexScope,
    RootId,
};
use serde::Serialize;

use crate::artifact::ArtifactDir;
use crate::engine::{self, EngineAdapter};
use crate::environment::RunConfig;
use crate::ocr::{Page, PageSet};
use crate::perf::platform::{process_cpu_ms, processor_busy_seconds};
use crate::stages::{self, Stage, Stages};
use crate::{Failure, Parsed, Result, parse_flags};

const DEFAULT_SECONDS: u64 = 5;
const MAX_SECONDS: u64 = 120;
const MAX_THREADS: usize = 1024;
/// One batch of text: the window of the semantic lane.
const PASSAGES: usize = 128;
/// The decoded pages of `--pages` stay in memory, so their number has a limit.
const MAX_PAGES: usize = 32;
/// How long the whole system is watched before the work.
const QUIET: Duration = Duration::from_secs(1);
/// How often the queue of the engine is looked at.
const LOOK: Duration = Duration::from_millis(20);
/// A queue that does not change for this long will not end by itself.
const STALL: Duration = Duration::from_secs(600);

/// The options of the three kinds of work, besides `--work`, `--backend`, and
/// `--output`.
const DIRECT_FLAGS: [&str; 5] = [
    "--threads",
    "--cores",
    "--quality",
    "--cpu-sets",
    "--seconds",
];
const OCR_FLAGS: [&str; 1] = ["--pages"];
const ENGINE_FLAGS: [&str; 5] = ["--mode", "--folder", "--data-dir", "--ocr", "--stages"];

/// How a run of the model alone uses its threads.
#[derive(Clone, Copy, Debug)]
struct Direct {
    threads: usize,
    placement: ThreadPlacement,
    seconds: u64,
}

#[derive(Debug)]
enum Job {
    Text(Direct),
    Ocr {
        direct: Direct,
        pages: Option<PathBuf>,
    },
    Engine {
        mode: GovernorMode,
        folder: PathBuf,
        data_dir: PathBuf,
        ocr: bool,
        stages: bool,
    },
}

#[derive(Debug)]
struct Options {
    backend: ProviderKind,
    output: PathBuf,
    job: Job,
}

/// Where the threads of the whole system were, in busy processors.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Busy {
    performance: f64,
    efficient: f64,
}

/// The busy processors of the **whole system**, of all programs, in the second
/// before the work and during it. What the work itself took is therefore only
/// estimated by their difference. `None` where the system does not say.
#[derive(Clone, Copy, Debug, Serialize)]
struct SystemBusy {
    before: Option<Busy>,
    during: Option<Busy>,
}

/// On which kind of core the calling thread was after each batch or page.
#[derive(Clone, Copy, Debug, Default, Serialize)]
struct Samples {
    performance: u64,
    efficient: u64,
    unknown: u64,
}

impl Samples {
    fn count(&mut self, core: Option<CoreChoice>) {
        match core {
            Some(CoreChoice::Performance) => self.performance += 1,
            Some(CoreChoice::Efficient) => self.efficient += 1,
            Some(CoreChoice::Any) | None => self.unknown += 1,
        }
    }
}

/// What one kind of work gave.
#[derive(Debug, Default)]
struct Outcome {
    /// The provider that served, also when it is not the one that was asked.
    provider: String,
    units: u64,
    caller_placed: Option<bool>,
    caller: Samples,
    pages: Option<usize>,
    ocr_provider: Option<String>,
    mode_kept: Option<bool>,
    files_embedded: Option<u64>,
    failed_jobs: Option<u64>,
    ocr_pages: Option<u64>,
    stages: Option<Vec<Stage>>,
}

/// What the machine did between the marks.
#[derive(Clone, Copy, Debug)]
struct Window {
    seconds: f64,
    process_cpu_seconds: Option<f64>,
    system_busy: SystemBusy,
}

#[derive(Serialize)]
struct TopologyFacts {
    logical: usize,
    performance_cores: usize,
    efficient_cores: usize,
    known: bool,
}

#[derive(Serialize)]
struct Report {
    schema_version: u32,
    work: &'static str,
    backend: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    threads: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cores: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quality: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_sets: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seconds_asked: Option<u64>,
    /// `folder` or `probe_page`; the folder itself is not named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pages_from: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pages: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode_kept: Option<bool>,
    provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    ocr_provider: Option<String>,
    /// Whether the system took the wish of the calling thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    caller_placed: Option<bool>,
    seconds: f64,
    units: u64,
    unit: &'static str,
    units_per_second: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    files_embedded: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_jobs: Option<u64>,
    process_cpu_seconds: Option<f64>,
    busy_cores: Option<f64>,
    topology: TopologyFacts,
    system_busy: SystemBusy,
    caller_core_samples: Samples,
    /// Pages that recognition read, only with `--ocr`.
    #[serde(skip_serializing_if = "Option::is_none")]
    ocr_pages: Option<u64>,
    /// Only with `--stages`.
    #[serde(skip_serializing_if = "Option::is_none")]
    stages: Option<Vec<Stage>>,
}

pub(crate) fn command(args: &[String]) -> Result<()> {
    let options = options(args)?;
    let artifacts = ArtifactDir::new(&options.output)?;
    match &options.job {
        Job::Text(direct) => text(&options, *direct, artifacts),
        Job::Ocr { direct, pages } => ocr(&options, *direct, pages.as_deref(), artifacts),
        Job::Engine {
            mode,
            folder,
            data_dir,
            ocr,
            stages,
        } => {
            let run = EngineRun {
                mode: *mode,
                folder,
                data_dir,
                ocr: *ocr,
                stages: *stages,
            };
            whole_engine(&options, &run, artifacts)
        }
    }
}

fn options(args: &[String]) -> Result<Options> {
    let mut allowed = vec!["--work", "--backend", "--output"];
    allowed.extend(DIRECT_FLAGS);
    allowed.extend(OCR_FLAGS);
    allowed.extend(ENGINE_FLAGS);
    let parsed = parse_flags(args, &allowed)?;
    let work = parsed.required("--work")?;
    let foreign: Vec<&str> = match work {
        "text" => [&OCR_FLAGS[..], &ENGINE_FLAGS].concat(),
        "ocr" => ENGINE_FLAGS.to_vec(),
        "engine" => [&DIRECT_FLAGS[..], &OCR_FLAGS].concat(),
        _ => return Err(Failure::usage("--work must be text, ocr, or engine")),
    };
    if let Some(flag) = foreign
        .iter()
        .find(|flag| parsed.value(flag).is_some() || parsed.flag(flag))
    {
        return Err(Failure::usage(format!(
            "{flag} does not belong to --work {work}"
        )));
    }
    let backend = match parsed.required("--backend")? {
        "cpu" => ProviderKind::Cpu,
        "webgpu" => ProviderKind::WebGpu,
        _ => return Err(Failure::usage("--backend must be cpu or webgpu")),
    };
    let output = PathBuf::from(parsed.required("--output")?);
    let job = match work {
        "text" => Job::Text(direct(&parsed)?),
        "ocr" => Job::Ocr {
            direct: direct(&parsed)?,
            pages: parsed.value("--pages").map(PathBuf::from),
        },
        _ => {
            let mode = match parsed.required("--mode")? {
                "default" => GovernorMode::Default,
                "full" => GovernorMode::FullSpeed,
                _ => return Err(Failure::usage("--mode must be default or full")),
            };
            let folder = PathBuf::from(parsed.required("--folder")?);
            let data_dir = PathBuf::from(parsed.required("--data-dir")?);
            if !folder.is_dir() {
                return Err(Failure::usage("--folder must be a folder"));
            }
            if engine::is_nonempty(&data_dir)? {
                return Err(Failure::usage("--data-dir must be empty"));
            }
            Job::Engine {
                mode,
                folder,
                data_dir,
                ocr: parsed.flag("--ocr"),
                stages: parsed.flag("--stages"),
            }
        }
    };
    Ok(Options {
        backend,
        output,
        job,
    })
}

fn direct(parsed: &Parsed) -> Result<Direct> {
    let threads = parsed
        .required("--threads")?
        .parse()
        .ok()
        .filter(|threads| (1..=MAX_THREADS).contains(threads))
        .ok_or_else(|| Failure::usage(format!("--threads must be in 1..={MAX_THREADS}")))?;
    let cores = match parsed.value("--cores").unwrap_or("any") {
        "any" => CoreChoice::Any,
        "efficient" => CoreChoice::Efficient,
        "performance" => CoreChoice::Performance,
        _ => {
            return Err(Failure::usage(
                "--cores must be any, efficient, or performance",
            ));
        }
    };
    let quality = match parsed.value("--quality").unwrap_or("system") {
        "system" => ThreadQuality::System,
        "eco" => ThreadQuality::Eco,
        "high" => ThreadQuality::High,
        _ => return Err(Failure::usage("--quality must be system, eco, or high")),
    };
    let seconds = match parsed.value("--seconds") {
        None => DEFAULT_SECONDS,
        Some(value) => value
            .parse()
            .ok()
            .filter(|seconds| (1..=MAX_SECONDS).contains(seconds))
            .ok_or_else(|| Failure::usage(format!("--seconds must be in 1..={MAX_SECONDS}")))?,
    };
    Ok(Direct {
        threads,
        placement: ThreadPlacement {
            cores,
            quality,
            cpu_sets: parsed.flag("--cpu-sets"),
        },
        seconds,
    })
}

fn engine_error(error: impl std::fmt::Display) -> Failure {
    Failure::engine(error.to_string())
}

fn variable(name: &str, what: &str) -> Result<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .ok_or_else(|| Failure::usage(format!("set {name} to {what}")))
}

/// The libraries and the model of a run of the model alone.
struct Assets {
    ort: PathBuf,
    webgpu: Option<PathBuf>,
    model: PathBuf,
}

impl Assets {
    fn find(model_variable: &str, what: &str) -> Result<Self> {
        Ok(Self {
            ort: variable("SEEKY_ORT_LIB", "the ONNX Runtime library")?,
            webgpu: std::env::var_os("SEEKY_WEBGPU_LIB").map(PathBuf::from),
            model: variable(model_variable, what)?,
        })
    }

    fn sessions<'a>(
        &'a self,
        cache_dir: &'a Path,
        provider: ProviderKind,
        direct: Direct,
    ) -> SessionOptions<'a> {
        SessionOptions {
            ort_library: &self.ort,
            webgpu_library: self.webgpu.as_deref(),
            model_dir: &self.model,
            cache_dir,
            provider,
            threads: direct.threads,
            placement: direct.placement,
        }
    }
}

fn text(options: &Options, direct: Direct, artifacts: ArtifactDir) -> Result<()> {
    let assets = Assets::find("SEEKY_MODEL_DIR", "the text model directory")?;
    let cache = artifacts.path("cache");
    let embedder = load_text(&assets.sessions(&cache, options.backend, direct))
        .map_err(|error| Failure::engine(error.to_string()))?;
    let passages = made_up_passages(PASSAGES);
    let passages: Vec<&str> = passages.iter().map(String::as_str).collect();
    let cancel = CancelToken::new();
    let batch = || {
        embedder
            .embed_passages(&passages, &cancel)
            .map(|vectors| vectors.len() as u64)
            .map_err(engine_error)
    };
    let placed = SystemPlacer.place(direct.placement);
    batch()?;
    let (outcome, window) = measure(cpu_topology(), || {
        let (units, caller) = work_for(direct.seconds, 1, batch)?;
        Ok(Outcome {
            provider: embedder.indexing_provider().label().to_string(),
            units,
            caller_placed: Some(placed),
            caller,
            ..Outcome::default()
        })
    })?;
    let report = report(options, cpu_topology(), outcome, window);
    end(&report)?;
    // The sessions hold files of the cache.
    drop(embedder);
    write(artifacts, &report)
}

fn ocr(
    options: &Options,
    direct: Direct,
    pages: Option<&Path>,
    artifacts: ArtifactDir,
) -> Result<()> {
    let assets = Assets::find("SEEKY_OCR_DIR", "the OCR manifest directory")?;
    let pages = match pages {
        Some(folder) => read_pages(folder)?,
        None => vec![probe_page()],
    };
    let cache = artifacts.path("cache");
    let engine = load_ocr(&assets.sessions(&cache, options.backend, direct))
        .map_err(|error| Failure::engine(error.to_string()))?;
    let recognize = |page: &Page| {
        engine
            .recognize_page_detailed(page.input(), &CancelToken::new())
            .map(|_| 1_u64)
            .map_err(|error| Failure::engine(format!("{}: {error}", page.label)))
    };
    let placed = SystemPlacer.place(direct.placement);
    for page in &pages {
        recognize(page)?;
    }
    let mut next = pages.iter().cycle();
    let (outcome, window) = measure(cpu_topology(), || {
        let (units, caller) = work_for(direct.seconds, pages.len(), || {
            next.next()
                .map_or_else(|| Err(Failure::dataset("no page")), recognize)
        })?;
        Ok(Outcome {
            provider: engine.active_provider().label().to_string(),
            units,
            caller_placed: Some(placed),
            caller,
            pages: Some(pages.len()),
            ..Outcome::default()
        })
    })?;
    let report = report(options, cpu_topology(), outcome, window);
    end(&report)?;
    drop(engine);
    write(artifacts, &report)
}

/// The page of the speed test of the application, which is drawn in code.
fn probe_page() -> Page {
    let (width, height, rgb) = speed_test_page();
    Page {
        label: "probe-page".into(),
        width,
        height,
        rgb,
    }
}

/// The pages of `--pages`, decoded by the rasterizers of the application before
/// the measurement.
fn read_pages(folder: &Path) -> Result<Vec<Page>> {
    let pdfium = std::env::var_os("SEEKY_PDFIUM_DLL").map(PathBuf::from);
    let set = PageSet::list(folder, Arc::new(DocumentRasterizers::new(pdfium)))?;
    let mut pages = Vec::new();
    set.walk(|label, decoded| {
        if let Ok(decoded) = decoded {
            pages.push(Page {
                label,
                width: decoded.image.width,
                height: decoded.image.height,
                rgb: decoded.image.rgb,
            });
        }
        Ok(if pages.len() < MAX_PAGES {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    })?;
    if pages.is_empty() {
        return Err(Failure::dataset("--pages holds no decodable page"));
    }
    Ok(pages)
}

/// Whole batches or pages until the time is over, and where the calling thread
/// was after each. `round` of them belong together and are always finished, so
/// that a fast and a slow model read the same pages equally often.
fn work_for(
    seconds: u64,
    round: usize,
    mut whole: impl FnMut() -> Result<u64>,
) -> Result<(u64, Samples)> {
    let length = Duration::from_secs(seconds);
    let started = Instant::now();
    let (mut units, mut samples) = (0, Samples::default());
    loop {
        for _ in 0..round.max(1) {
            units += whole()?;
            samples.count(SystemPlacer.current_core());
        }
        if started.elapsed() >= length {
            return Ok((units, samples));
        }
    }
}

/// What `--work engine` was asked for.
struct EngineRun<'a> {
    mode: GovernorMode,
    folder: &'a Path,
    data_dir: &'a Path,
    ocr: bool,
    stages: bool,
}

fn whole_engine(options: &Options, run: &EngineRun<'_>, artifacts: ArtifactDir) -> Result<()> {
    let data_dir = run.data_dir;
    // Without them the engine would index without the model and look fast.
    variable("SEEKY_ORT_LIB", "the ONNX Runtime library")?;
    variable("SEEKY_MODEL_DIR", "the text model directory")?;
    if run.ocr {
        variable("SEEKY_OCR_DIR", "the OCR manifest directory")?;
        variable("SEEKY_PDFIUM_DLL", "the PDFium library")?;
    }
    // Before the engine starts its threads.
    let stages = run.stages.then(Stages::new);
    if let Some(stages) = &stages {
        tracing::subscriber::set_global_default(stages.subscriber()).map_err(|_| {
            Failure::usage("--stages cannot run together with SEEKY_BENCH_INDEX_TRACE")
        })?;
    }
    let warm_up = data_dir.join("warm-up");
    std::fs::create_dir_all(&warm_up)
        .map_err(|error| Failure::engine(format!("--data-dir: {}", error.kind())))?;
    let config = RunConfig {
        name: "modes".into(),
        backend: backend_name(options.backend).into(),
        semantic: true,
        measured_auto: false,
        ranking: None,
    };
    let adapter = EngineAdapter::open(&data_dir.join("data"), &config)?;
    let engine = adapter.engine();
    if run.ocr {
        // Before the folder is added, so that its walk takes the pictures.
        adapter.set_classes(false, true)?;
    }
    let root = queue_after_warm_up(engine, &warm_up, run.folder)?;
    if run.ocr && !engine::recognizes_text(engine) {
        return Err(Failure::engine("the OCR model did not load"));
    }
    let (outcome, window) = measure(cpu_topology(), || {
        if let Some(stages) = &stages {
            stages.begin();
        }
        let mut outcome = index(engine, root, run.mode, run.ocr)?;
        outcome.stages = stages.as_ref().map(Stages::end);
        Ok(outcome)
    })?;
    let report = report(options, cpu_topology(), outcome, window);
    end(&report)?;
    if let Some(found) = &report.stages {
        say(&stages::table(found, report.seconds))?;
    }
    adapter.shutdown()?;
    write(artifacts, &report)
}

/// Load the text model with a first pass over an empty folder, so that the
/// measured files get their vectors from the first one on. Then pause the
/// governor and add the folder, whose files nothing reads yet.
fn queue_after_warm_up(engine: &Engine, warm_up: &Path, folder: &Path) -> Result<RootId> {
    engine.index_path(warm_up).map_err(engine_error)?;
    if serving(engine, ComponentRole::IndexingEmbedding).is_none() {
        return Err(Failure::engine("the text model did not load"));
    }
    engine
        .index_control()
        .set_mode(GovernorMode::Paused)
        .map_err(engine_error)?;
    let root = engine.add_root(folder).map_err(engine_error)?;
    engine
        .set_root_watching(&root.id, false)
        .map_err(engine_error)?;
    Ok(root.id)
}

/// The label of the provider of a component whose sessions are loaded.
fn serving(engine: &Engine, role: ComponentRole) -> Option<&'static str> {
    engine
        .component_routing()
        .into_iter()
        .find(|entry| entry.role == role && entry.status == ComponentStatus::Active)?
        .provider
        .map(|provider| provider.kind.label())
}

fn drained(status: &IndexStatus) -> bool {
    status.queued_since_ms.is_none()
        && status
            .lanes
            .iter()
            .all(|lane| lane.pending == 0 && lane.in_flight == 0)
}

/// Whether the work still runs in the chosen mode. Full speed ends by itself when
/// nothing is left, which is no change.
///
/// One status holds the queue of a moment before its mode. When the mode ended in
/// between, only a second look shows that the queue is empty.
fn mode_kept(
    status: &IndexStatus,
    mode: GovernorMode,
    look_again: impl FnOnce() -> IndexStatus,
) -> bool {
    let kept = |status: &IndexStatus| drained(status) || status.governor.mode == mode;
    kept(status) || kept(&look_again())
}

/// Queue the folder while the governor is paused, choose the mode, which starts
/// the work, and wait until the queue is empty.
fn index(engine: &Engine, root: RootId, mode: GovernorMode, ocr_on: bool) -> Result<Outcome> {
    let control = engine.index_control();
    // One event for each finished job says what recognition did with its file.
    let events = ocr_on.then(|| control.subscribe());
    let handle = control
        .reindex(ReindexScope::Root(root))
        .map_err(engine_error)?;
    control.set_mode(mode).map_err(engine_error)?;
    let waiter = std::thread::spawn(move || handle.wait());
    let mut kept = true;
    // Read while the work runs: the end of full speed may release the sessions.
    let mut text = BTreeSet::new();
    let mut ocr = BTreeSet::new();
    let mut asked: Option<Instant> = None;
    let mut progress = (Vec::new(), Instant::now());
    let status = loop {
        let status = control.status();
        let done = drained(&status) && waiter.is_finished();
        kept &= mode_kept(&status, mode, || control.status());
        if done || asked.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
            text.extend(serving(engine, ComponentRole::IndexingEmbedding));
            ocr.extend(serving(engine, ComponentRole::Ocr));
            asked = Some(Instant::now());
        }
        if done {
            break status;
        }
        let now: Vec<(u64, u64)> = status
            .lanes
            .iter()
            .map(|lane| (lane.pending, lane.in_flight))
            .collect();
        if now != progress.0 {
            progress = (now, Instant::now());
        } else if progress.1.elapsed() >= STALL {
            return Err(Failure::engine("the queue does not move"));
        }
        std::thread::sleep(LOOK);
    };
    let summary = waiter
        .join()
        .map_err(|_| Failure::engine("the wait for the folder failed"))?;
    if summary.cancelled {
        return Err(Failure::engine("the indexing was cancelled"));
    }
    // A job sends its event before the wait for the folder ends.
    let ocr_pages = events.map(|events| {
        events
            .try_iter()
            .filter_map(|event| match event {
                IndexerEvent::JobFinished { ocr, .. } => ocr,
                _ => None,
            })
            .map(|file| u64::from(file.pages_ocrd))
            .sum()
    });
    let coverage = status.coverage.first();
    let joined = |labels: BTreeSet<&str>| {
        (!labels.is_empty()).then(|| labels.into_iter().collect::<Vec<_>>().join("+"))
    };
    Ok(Outcome {
        provider: joined(text).unwrap_or_else(|| "unknown".into()),
        units: coverage.map_or(0, |text| text.files_total),
        ocr_provider: joined(ocr),
        mode_kept: Some(kept),
        files_embedded: coverage.map(|text| text.files_complete),
        failed_jobs: Some(status.lanes.iter().map(|lane| lane.failed).sum()),
        ocr_pages,
        ..Outcome::default()
    })
}

/// The meters at one moment.
struct Reading {
    at: Instant,
    process_ms: Option<u64>,
    busy: Option<Vec<f64>>,
}

impl Reading {
    fn now() -> Self {
        Self {
            at: Instant::now(),
            process_ms: process_cpu_ms(),
            busy: processor_busy_seconds(),
        }
    }
}

/// One line of the protocol with the script outside.
fn say(line: &str) -> Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}")
        .and_then(|()| out.flush())
        .map_err(|error| Failure::report(format!("standard output: {}", error.kind())))
}

/// Watch the quiet system, say `modes: begin`, and do the work.
fn measure(
    topology: &CpuTopology,
    work: impl FnOnce() -> Result<Outcome>,
) -> Result<(Outcome, Window)> {
    let quiet = Reading::now();
    std::thread::sleep(QUIET);
    say("modes: begin")?;
    let start = Reading::now();
    let outcome = work()?;
    let end = Reading::now();
    Ok((outcome, window(topology, &quiet, &start, &end)))
}

fn window(topology: &CpuTopology, quiet: &Reading, start: &Reading, end: &Reading) -> Window {
    let busy = |from: &Reading, to: &Reading| {
        busy_by_kind(
            topology,
            from.busy.as_deref()?,
            to.busy.as_deref()?,
            to.at.duration_since(from.at).as_secs_f64(),
        )
    };
    Window {
        seconds: end.at.duration_since(start.at).as_secs_f64(),
        process_cpu_seconds: start
            .process_ms
            .zip(end.process_ms)
            .map(|(a, b)| b.saturating_sub(a) as f64 / 1_000.0),
        system_busy: SystemBusy {
            before: busy(quiet, start),
            during: busy(start, end),
        },
    }
}

/// The mean busy processors of each kind between two readings of
/// [`processor_busy_seconds`], whose index is the number in group 0. Every
/// processor that is not known to be efficient counts as performance.
fn busy_by_kind(
    topology: &CpuTopology,
    before: &[f64],
    after: &[f64],
    wall_seconds: f64,
) -> Option<Busy> {
    if wall_seconds <= 0.0 {
        return None;
    }
    let mut busy = Busy {
        performance: 0.0,
        efficient: 0.0,
    };
    for (number, (before, after)) in before.iter().zip(after).enumerate() {
        let processors = (after - before).max(0.0) / wall_seconds;
        let kind = u8::try_from(number)
            .ok()
            .and_then(|number| topology.kind_of(0, number));
        if kind == Some(CoreChoice::Efficient) {
            busy.efficient += processors;
        } else {
            busy.performance += processors;
        }
    }
    Some(busy)
}

fn backend_name(backend: ProviderKind) -> &'static str {
    if backend == ProviderKind::WebGpu {
        "webgpu"
    } else {
        "cpu"
    }
}

fn report(options: &Options, topology: &CpuTopology, outcome: Outcome, window: Window) -> Report {
    let (work, unit, direct, mode, pages_from) = match &options.job {
        Job::Text(direct) => ("text", "passages", Some(direct), None, None),
        Job::Ocr { direct, pages } => {
            let from = if pages.is_some() {
                "folder"
            } else {
                "probe_page"
            };
            ("ocr", "pages", Some(direct), None, Some(from))
        }
        Job::Engine { mode, .. } => ("engine", "files", None, Some(*mode), None),
    };
    Report {
        schema_version: 1,
        work,
        backend: backend_name(options.backend),
        threads: direct.map(|direct| direct.threads),
        cores: direct.map(|direct| match direct.placement.cores {
            CoreChoice::Any => "any",
            CoreChoice::Efficient => "efficient",
            CoreChoice::Performance => "performance",
        }),
        quality: direct.map(|direct| match direct.placement.quality {
            ThreadQuality::System => "system",
            ThreadQuality::Eco => "eco",
            ThreadQuality::High => "high",
        }),
        cpu_sets: direct.map(|direct| direct.placement.cpu_sets),
        seconds_asked: direct.map(|direct| direct.seconds),
        pages_from,
        pages: outcome.pages,
        mode: mode.map(|mode| {
            if mode == GovernorMode::FullSpeed {
                "full"
            } else {
                "default"
            }
        }),
        mode_kept: outcome.mode_kept,
        provider: outcome.provider,
        ocr_provider: outcome.ocr_provider,
        caller_placed: outcome.caller_placed,
        seconds: window.seconds,
        units: outcome.units,
        unit,
        units_per_second: outcome.units as f64 / window.seconds.max(f64::EPSILON),
        files_embedded: outcome.files_embedded,
        failed_jobs: outcome.failed_jobs,
        process_cpu_seconds: window.process_cpu_seconds,
        busy_cores: window
            .process_cpu_seconds
            .map(|cpu| cpu / window.seconds.max(f64::EPSILON)),
        topology: TopologyFacts {
            logical: topology.logical_processors(),
            performance_cores: topology.physical_cores(CoreChoice::Performance),
            efficient_cores: if topology.is_hybrid() {
                topology.physical_cores(CoreChoice::Efficient)
            } else {
                0
            },
            known: topology.is_known(),
        },
        system_busy: window.system_busy,
        caller_core_samples: outcome.caller,
        ocr_pages: outcome.ocr_pages,
        stages: outcome.stages,
    }
}

fn end(report: &Report) -> Result<()> {
    let line = serde_json::to_string(report)
        .map_err(|error| Failure::report(format!("cannot serialize the result: {error}")))?;
    say(&format!("modes: end {line}"))
}

fn write(artifacts: ArtifactDir, report: &Report) -> Result<()> {
    let cache = artifacts.path("cache");
    if cache.exists() {
        std::fs::remove_dir_all(&cache).map_err(|error| {
            Failure::report(format!("cannot remove the session cache: {}", error.kind()))
        })?;
    }
    artifacts.write_json("modes.json", report)?;
    artifacts.commit()
}

/// Small words of English and Portuguese for the made-up passages.
#[rustfmt::skip]
const WORDS: [&str; 48] = [
    "the", "report", "shows", "stable", "revenue", "for", "each", "quarter", "invoice", "archive",
    "contract", "maintenance", "schedule", "backup", "search", "results", "folder", "meeting",
    "notes", "deadline", "owner", "network", "disk", "certificate", "contrato", "arquivo", "nota",
    "recibo", "prazo", "pasta", "busca", "resultado", "cliente", "pagamento", "projeto", "equipe",
    "custo", "semana", "de", "para", "com", "uma", "antes", "depois", "local", "of", "and", "with",
];

/// A fixed-seed generator (xorshift64*), so that two runs do the same work.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize % limit
    }

    fn word(&mut self) -> &'static str {
        WORDS[self.below(WORDS.len())]
    }

    /// Words with spaces between them, at most `limit` characters.
    fn words(&mut self, limit: usize) -> String {
        let mut text = String::with_capacity(limit);
        text.push_str(self.word());
        loop {
            let word = self.word();
            if text.len() + 1 + word.len() > limit {
                return text;
            }
            text.push(' ');
            text.push_str(word);
        }
    }
}

/// Passages of 900 to 1,400 characters.
fn made_up_passages(count: usize) -> Vec<String> {
    let mut random = Random(0x5EEC_0001);
    (0..count)
        .map(|_| {
            // The last word that did not fit costs less than 20 characters.
            let limit = 920 + random.below(481);
            random.words(limit)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_engine::indexing::fake_embedder::ByteEmbedder;
    use seeky_engine::indexing::mode_benchmark::LogicalCpu;
    use seeky_engine::{EngineConfig, EngineEvents, IndexHealth, IndexProgress};

    struct Quiet;

    impl EngineEvents for Quiet {
        fn index_progress(&self, _: &IndexProgress) {}
        fn index_health(&self, _: &IndexHealth) {}
    }

    fn processor(classes: &[u8]) -> CpuTopology {
        CpuTopology::new(
            (0_u8..)
                .zip(classes)
                .map(|(number, class)| LogicalCpu {
                    id: 256 + u32::from(number),
                    group: 0,
                    number,
                    core: u32::from(number),
                    class: *class,
                })
                .collect(),
        )
    }

    #[test]
    fn a_run_ends_only_after_whole_rounds() {
        // The time is over at once, and all three pages are read all the same.
        let mut read = Vec::new();
        let (units, _) = work_for(0, 3, || {
            read.push(read.len());
            Ok(1)
        })
        .expect("work");
        assert_eq!((units, read.len()), (3, 3));
    }

    #[test]
    fn busy_time_is_split_by_kind_of_core() {
        let hybrid = processor(&[1, 0, 1, 0]);
        let before = [10.0, 10.0, 10.0, 10.0];
        let after = [12.0, 11.0, 10.5, 14.0];
        let split = |performance, efficient| {
            Some(Busy {
                performance,
                efficient,
            })
        };
        assert_eq!(
            busy_by_kind(&hybrid, &before, &after, 2.0),
            split(1.25, 2.5)
        );
        // One class and an unknown processor: all count as performance.
        for alike in [processor(&[0; 4]), CpuTopology::unknown(4)] {
            assert_eq!(busy_by_kind(&alike, &before, &after, 2.0), split(3.75, 0.0));
        }
        // A processor that the description does not list.
        assert_eq!(
            busy_by_kind(&processor(&[1, 0]), &before, &after, 2.0),
            split(1.25 + 2.0, 0.5)
        );
        // Only what both readings have is counted.
        assert_eq!(
            busy_by_kind(&hybrid, &before, &after[..2], 2.0),
            split(1.0, 0.5)
        );
        assert_eq!(
            busy_by_kind(&hybrid, &before[..1], &after, 2.0),
            split(1.0, 0.0)
        );
        assert_eq!(busy_by_kind(&hybrid, &before, &after, 0.0), None);
    }

    #[test]
    fn made_up_passages_are_always_the_same() {
        let passages = made_up_passages(PASSAGES);
        assert_eq!(passages.len(), PASSAGES);
        for passage in &passages {
            let length = passage.chars().count();
            assert!((900..=1_400).contains(&length), "{length}");
        }
        assert_eq!(passages, made_up_passages(PASSAGES));
        assert_ne!(passages[0], passages[1]);
    }

    #[test]
    fn a_cpu_sets_flag_takes_no_value() {
        let args: Vec<String> = [
            "--work",
            "text",
            "--backend",
            "webgpu",
            "--cpu-sets",
            "--threads",
            "6",
            "--output",
            "o",
        ]
        .map(String::from)
        .to_vec();
        let options = options(&args).expect("options");
        let Job::Text(direct) = options.job else {
            panic!("text work");
        };
        assert_eq!(options.backend, ProviderKind::WebGpu);
        assert_eq!(
            (direct.threads, direct.seconds, direct.placement),
            (
                6,
                DEFAULT_SECONDS,
                ThreadPlacement {
                    cpu_sets: true,
                    ..ThreadPlacement::default()
                }
            )
        );
    }

    #[test]
    fn full_speed_that_ends_during_a_look_was_kept() {
        let seen = |pending, mode| {
            let mut status = IndexStatus::default();
            status.lanes[0].pending = pending;
            status.governor.mode = mode;
            status
        };
        let (full, default) = (GovernorMode::FullSpeed, GovernorMode::Default);
        assert!(mode_kept(&seen(3, full), full, || unreachable!()));
        assert!(mode_kept(&seen(1, default), full, || seen(0, default)));
        assert!(!mode_kept(&seen(3, default), full, || seen(2, default)));
    }

    #[test]
    fn ocr_and_stages_are_flags_of_the_engine_only() {
        let base = tempfile::tempdir().expect("temporary directory");
        let folder = base.path().to_str().expect("path").to_owned();
        let data = base.path().join("data").to_str().expect("path").to_owned();
        let parse = |work: &str, more: &[&str]| {
            let mut args = vec!["--work", work, "--backend", "cpu", "--output", "o"];
            args.extend(more);
            options(&args.into_iter().map(String::from).collect::<Vec<_>>())
        };
        let engine = [
            "--mode",
            "full",
            "--folder",
            folder.as_str(),
            "--data-dir",
            data.as_str(),
        ];
        for (more, expected) in [
            (&[][..], (false, false)),
            (&["--ocr"], (true, false)),
            (&["--stages"], (false, true)),
            (&["--stages", "--ocr"], (true, true)),
        ] {
            let args = [&engine[..], more].concat();
            let Job::Engine { ocr, stages, .. } = parse("engine", &args).expect("options").job
            else {
                panic!("engine work");
            };
            assert_eq!((ocr, stages), expected, "{more:?}");
        }
        for work in ["text", "ocr"] {
            for flag in ["--ocr", "--stages"] {
                let failure = parse(work, &["--threads", "1", flag]).expect_err("foreign flag");
                assert!(failure.message.contains(flag), "{}", failure.message);
            }
        }
    }

    #[test]
    fn a_result_without_the_new_flags_has_no_new_field() {
        let options = Options {
            backend: ProviderKind::Cpu,
            output: PathBuf::from("o"),
            job: Job::Engine {
                mode: GovernorMode::Default,
                folder: PathBuf::from("f"),
                data_dir: PathBuf::from("d"),
                ocr: false,
                stages: false,
            },
        };
        let window = Window {
            seconds: 1.0,
            process_cpu_seconds: None,
            system_busy: SystemBusy {
                before: None,
                during: None,
            },
        };
        let json = |outcome| {
            serde_json::to_value(report(&options, &processor(&[0]), outcome, window))
                .expect("report")
        };
        let plain = json(Outcome::default());
        let with = json(Outcome {
            ocr_pages: Some(3),
            stages: Some(Vec::new()),
            ..Outcome::default()
        });
        for field in ["ocr_pages", "stages"] {
            assert!(plain.get(field).is_none(), "{field}");
            assert!(with.get(field).is_some(), "{field}");
        }
        assert_eq!(
            with.as_object().map(serde_json::Map::len),
            plain.as_object().map(|fields| fields.len() + 2)
        );
    }

    // The path of `--work engine`, with a stand-in for the model.
    #[test]
    fn the_queued_folder_is_indexed_when_the_mode_starts_the_work() {
        let base = tempfile::tempdir().expect("temporary directory");
        let (folder, warm_up) = (base.path().join("folder"), base.path().join("warm-up"));
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::create_dir_all(&warm_up).expect("warm-up");
        for index in 0..5 {
            std::fs::write(
                folder.join(format!("note-{index}.txt")),
                format!("note {index} about the maintenance contract\n"),
            )
            .expect("write");
        }
        // Not a lexical engine: its semantic lane writes no vector.
        for (number, mode) in [GovernorMode::Default, GovernorMode::FullSpeed]
            .into_iter()
            .enumerate()
        {
            let config = EngineConfig {
                data_dir: base.path().join(format!("data-{number}")),
                resource_dir: None,
            };
            let engine = Engine::open_with_provider_paths_for_test(
                config,
                Arc::new(Quiet),
                None,
                None,
                None,
            )
            .expect("engine");
            engine
                .install_embedder_for_test(ByteEmbedder::new_shared())
                .expect("stand-in");
            let root = queue_after_warm_up(&engine, &warm_up, &folder).expect("queued");
            let outcome = index(&engine, root, mode, number == 1).expect("indexed");
            // No text in images here: the count is asked for or left out.
            assert_eq!(outcome.ocr_pages, (number == 1).then_some(0));
            assert_eq!(outcome.units, 5);
            assert_eq!(outcome.files_embedded, Some(5));
            assert_eq!(outcome.failed_jobs, Some(0));
            // Full speed ends when nothing is left, which is no change.
            assert_eq!(outcome.mode_kept, Some(true));
            assert_eq!(outcome.provider, "cpu");
            engine.shutdown_and_wait().expect("shutdown");
        }
    }

    #[test]
    fn a_result_names_no_path() {
        let folder = PathBuf::from("Q:/private-folder/secret-papers");
        let direct = Direct {
            threads: 2,
            placement: ThreadPlacement::default(),
            seconds: 5,
        };
        for job in [
            Job::Ocr {
                direct,
                pages: Some(folder.clone()),
            },
            Job::Engine {
                mode: GovernorMode::FullSpeed,
                folder: folder.clone(),
                data_dir: folder.join("data"),
                ocr: true,
                stages: true,
            },
        ] {
            let options = Options {
                backend: ProviderKind::Cpu,
                output: folder.join("out"),
                job,
            };
            let window = Window {
                seconds: 2.0,
                process_cpu_seconds: Some(3.0),
                system_busy: SystemBusy {
                    before: None,
                    during: None,
                },
            };
            let outcome = Outcome {
                provider: "cpu".into(),
                units: 4,
                ..Outcome::default()
            };
            let result = report(&options, &CpuTopology::unknown(8), outcome, window);
            let json = serde_json::to_string(&result).expect("json");
            for word in ["private-folder", "secret", "Q:"] {
                assert!(!json.contains(word), "{json}");
            }
            assert!(json.contains("\"units_per_second\":2.0"), "{json}");
            assert!(json.contains("\"busy_cores\":1.5"), "{json}");
        }
    }
}
