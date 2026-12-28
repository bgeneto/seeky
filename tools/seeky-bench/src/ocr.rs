//! `seeky-bench ocr`: the OCR Stage B measurement (WP-3.8 slice 5,
//! SPEC-0009-R23/R24; methodology §5.4 O1, O2, O4b and §5.1 S2/S5 while OCR
//! runs).
//!
//! It drives the product OCR engine (`seeky-infer`'s PP-OCRv6 det+rec through
//! `ModelRegistry::load_ocr_engine`) on a directory of pictures and PDFs, and
//! optionally measures hybrid search latency on an existing index while OCR runs
//! on another thread. The pages are read by the rasterizers of the application
//! with its default settings, one page at a time, as its OCR step does.
//!
//! Inputs may be private documents. By default nothing about them is written:
//! no file name, no path, no recognized text. Pages are labelled by ordinal
//! only, and the report carries counts and timings. `--text-dir` is the one
//! exception, for public test pages: it writes the recognized text of each page
//! under its ordinal to an empty folder outside every Git repository.
//! `results.json` never holds text.
//!
//! Development inputs, read by the harness (never by a release engine):
//! `SEEKY_ORT_LIB`, `SEEKY_WEBGPU_LIB`, `SEEKY_OCR_DIR`, and `SEEKY_PDFIUM_DLL`.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use seeky_engine::indexing::ocr_benchmark::{
    CancelToken, ImageInput, MeasurementTable, OcrEngine, PageImage, ProviderAvailability,
    load_ocr, resolve_ocr_policy,
};
use seeky_engine::indexing::{DocumentRasterizers, OcrRasterizers, OcrRunConfig};
use seeky_engine::{ProviderPolicy, SearchOptions, SearchRequest};
use serde_json::{Value, json};

use crate::engine::{self, EngineAdapter};
use crate::environment::RunConfig;

use crate::perf::platform::current_rss_bytes;
use crate::perf::stats::{interference_ratio, latency_metrics};
use crate::private_index::refuse_repository;
use crate::{Failure, Result};

/// O1: CPU default tier, seconds per page at p95.
pub const O1_P95_MS: f64 = 2_000.0;
/// O2: peak RSS added by OCR.
pub const O2_ADDED_RSS_BYTES: u64 = 1_000_000_000;
/// O4b: share of no-text images that produce text.
pub const O4B_MAX_SHARE: f64 = 0.01;
/// S2: hybrid search p95 while OCR runs.
pub const S2_P95_MS: f64 = 120.0;
/// S5: interference ratio while OCR runs.
pub const S5_MAX_RATIO: f64 = 1.5;
const BOOTSTRAP_RESAMPLES: usize = 2_000;
const SYNTHETIC_WIDTH: u32 = 1_240;
const SYNTHETIC_HEIGHT: u32 = 1_754;

/// One synthetic page held in memory.
pub struct Page {
    /// Ordinal label, e.g. `no-text-3`.
    pub label: String,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// RGB8 pixels.
    pub rgb: Vec<u8>,
}

impl Page {
    pub(crate) fn input(&self) -> ImageInput<'_> {
        ImageInput::Rgb8 {
            width: self.width,
            height: self.height,
            bytes: &self.rgb,
        }
    }
}

/// Execution provider an OCR run asks the product engine to select
/// (`--backend`).
///
/// The engine always keeps CPU parity and falls back on a provider failure
/// (ADR-0049, SPEC-0012-R55); the report records the provider the session
/// actually ran on, so an `auto` or `webgpu` request that fell back is visible
/// instead of implied.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum OcrBackend {
    /// CPU only.
    Cpu,
    /// WebGPU with a CPU fallback.
    WebGpu,
    /// The engine's measured `Auto` rule (CPU until a measurement exists).
    #[default]
    Auto,
}

impl OcrBackend {
    /// Parse a `--backend` value.
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "cpu" => Ok(Self::Cpu),
            "webgpu" | "gpu" => Ok(Self::WebGpu),
            "auto" => Ok(Self::Auto),
            other => Err(Failure::usage(format!(
                "--backend must be cpu, webgpu, or auto (got {other:?})"
            ))),
        }
    }

    /// Report label of the request.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::WebGpu => "webgpu",
            Self::Auto => "auto",
        }
    }

    /// The provider policy the product engine resolves for this request.
    #[must_use]
    pub fn policy(self) -> ProviderPolicy {
        match self {
            Self::Cpu => ProviderPolicy::Explicit(seeky_engine::ProviderKind::Cpu),
            Self::WebGpu => ProviderPolicy::Explicit(seeky_engine::ProviderKind::WebGpu),
            Self::Auto => ProviderPolicy::Auto,
        }
    }

    /// Resolve this backend request against a persisted measurement table and
    /// available providers so `Auto` yields an explicit provider choice
    /// (SPEC-0009-R14, SPEC-0012-R4/R55).
    #[must_use]
    pub fn resolve_policy(
        self,
        model_revision: &str,
        variant_id: &str,
        providers: &[ProviderAvailability],
        measurements: &MeasurementTable,
    ) -> ProviderPolicy {
        resolve_ocr_policy(
            self.policy(),
            model_revision,
            variant_id,
            providers,
            measurements,
        )
    }
}

/// Separated per-page timings of one OCR run.
///
/// `raster_ms` (decode or rasterize) is measured here, outside the engine;
/// `det_ms`, `rec_ms`, and `page_ms` come from the per-page timings the OCR
/// engine reports (SPEC-0009-R8, R37). A page whose engine reports no timings
/// leaves `det_ms` and `rec_ms` empty rather than fabricating a zero, and the
/// report says why.
#[derive(Clone, Debug, Default)]
pub struct StageTimings {
    /// Decode or rasterize time per page, in milliseconds.
    pub raster_ms: Vec<f64>,
    /// Detection time per page, in milliseconds.
    pub det_ms: Vec<f64>,
    /// Recognition time per page, in milliseconds.
    pub rec_ms: Vec<f64>,
    /// Whole-page recognition time per page (detection plus recognition), in
    /// milliseconds.
    pub page_ms: Vec<f64>,
}

impl StageTimings {
    /// The report block: every key is present, and a stage the engine cannot
    /// separate is null (SPEC-0003-R27).
    #[must_use]
    pub fn to_json(&self) -> Value {
        let list = |values: &[f64]| {
            if values.is_empty() {
                Value::Null
            } else {
                json!(values)
            }
        };
        json!({
            "raster_ms": list(&self.raster_ms),
            "det_ms": list(&self.det_ms),
            "rec_ms": list(&self.rec_ms),
            "page_ms": list(&self.page_ms),
        })
    }

    /// Warnings for the timings this run cannot separate.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if self.det_ms.is_empty() || self.rec_ms.is_empty() {
            warnings.push(
                "stages.det_ms and stages.rec_ms unavailable: this engine reported no per-page stage timings for the measured pages, so detection and recognition are not separable here"
                    .to_string(),
            );
        }
        warnings
    }
}

/// Deterministic no-text pages for O4b (SPEC-0009 R-b: the expanded slice).
///
/// Kinds cycle through flat white, flat grays, flat black, low-amplitude
/// noise, heavy noise ("paper grain"), and horizontal/vertical gradients, all
/// from a fixed-seed generator so two runs see the same pixels.
///
/// A page is made when it is asked for, so a large set does not lie in memory.
pub fn synthetic_no_text_pages(count: usize, seed: u64) -> impl Iterator<Item = Page> {
    let mut state = seed | 1;
    let mut next = move || {
        // xorshift64*: deterministic, dependency-free.
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let (width, height) = (SYNTHETIC_WIDTH, SYNTHETIC_HEIGHT);
    let pixels = (width * height) as usize;
    (0..count).map(move |index| {
        let kind = index % 8;
        let mut rgb = Vec::with_capacity(pixels * 3);
        for position in 0..pixels {
            let x = (position % width as usize) as u32;
            let y = (position / width as usize) as u32;
            let value: u8 = match kind {
                0 => 255,
                1 => 230,
                2 => 128,
                3 => 0,
                4 => 240_u8.saturating_add((next() % 16) as u8),
                5 => (96 + next() % 128) as u8,
                6 => (x * 255 / width.max(1)) as u8,
                _ => (y * 255 / height.max(1)) as u8,
            };
            rgb.extend_from_slice(&[value, value, value]);
        }
        Page {
            label: format!("no-text-{}", index + 1),
            width,
            height,
            rgb,
        }
    })
}

/// One picture or PDF of `--pages`.
struct Document {
    /// Ordinal label, e.g. `image-1` or `pdf-2`; never the file name.
    label: String,
    path: PathBuf,
    pdf: bool,
}

/// The documents of `--pages` (sorted by file name, names never recorded). No
/// pixel of them is in memory.
pub(crate) struct PageSet {
    rasterizers: Arc<dyn OcrRasterizers>,
    documents: Vec<Document>,
    /// Why a file is not measured.
    skipped: Vec<String>,
    /// Held by every decoded page, so that a test can count them.
    live: Arc<()>,
}

/// One decoded page. Dropping it frees its pixels.
pub(crate) struct Decoded {
    pub(crate) image: PageImage,
    /// Decode or rasterize time, in milliseconds.
    raster_ms: f64,
    _live: Arc<()>,
}

impl Decoded {
    fn input(&self) -> ImageInput<'_> {
        ImageInput::Rgb8 {
            width: self.image.width,
            height: self.image.height,
            bytes: &self.image.rgb,
        }
    }
}

impl PageSet {
    pub(crate) fn list(dir: &Path, rasterizers: Arc<dyn OcrRasterizers>) -> Result<Self> {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|error| Failure::dataset(format!("--pages cannot be read: {}", error.kind())))?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.is_file())
            .collect();
        entries.sort();
        let mut documents = Vec::new();
        let mut skipped = Vec::new();
        let (mut images, mut pdfs) = (0_usize, 0_usize);
        for path in entries {
            let pdf = path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"));
            let supported = rasterizers.supports_path(&path);
            let label = if pdf {
                pdfs += 1;
                format!("pdf-{pdfs}")
            } else if supported {
                images += 1;
                format!("image-{images}")
            } else {
                continue;
            };
            if supported {
                documents.push(Document { label, path, pdf });
            } else {
                // Without its library the application reads no PDF.
                skipped.push(format!("{label} skipped: SEEKY_PDFIUM_DLL is not set"));
            }
        }
        if documents.is_empty() {
            return Err(no_page(&skipped));
        }
        Ok(Self {
            rasterizers,
            documents,
            skipped,
            live: Arc::new(()),
        })
    }

    /// Decode the pages one at a time, as the OCR step of the application does.
    /// `visit` owns each page, so it is gone before the next one is decoded. A
    /// page that cannot be decoded is given as the reason.
    pub(crate) fn walk(
        &self,
        mut visit: impl FnMut(String, std::result::Result<Decoded, String>) -> Result<ControlFlow<()>>,
    ) -> Result<()> {
        let config = OcrRunConfig::default().raster();
        for document in &self.documents {
            // Kept for one document only: it holds the bytes of its file.
            let Some((rasterizer, count)) = self
                .rasterizers
                .rasterizer(&document.path)
                .ok()
                .filter(|(_, count)| *count > 0)
            else {
                let reason = "cannot be opened or has no page".to_string();
                if visit(document.label.clone(), Err(reason))?.is_break() {
                    return Ok(());
                }
                continue;
            };
            for page in 1..=count {
                let label = if document.pdf || count > 1 {
                    format!("{}/page-{page}", document.label)
                } else {
                    document.label.clone()
                };
                let start = Instant::now();
                let decoded = rasterizer
                    .render(page, &config.request())
                    .map(|image| Decoded {
                        image,
                        raster_ms: start.elapsed().as_secs_f64() * 1_000.0,
                        _live: Arc::clone(&self.live),
                    })
                    .map_err(|error| format!("{error:?}"));
                if visit(label, decoded)?.is_break() {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

/// The failure of a set without a page to measure, with the reason of each.
fn no_page(skipped: &[String]) -> Failure {
    let mut message = "--pages holds no decodable page".to_string();
    if !skipped.is_empty() {
        message = format!("{message}: {}", skipped.join("; "));
    }
    Failure::dataset(message)
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn load_engine(
    cache: &Path,
    backend: OcrBackend,
    measurements: Option<&MeasurementTable>,
) -> Result<(Arc<dyn OcrEngine>, f64, Vec<String>)> {
    let ort = env_path("SEEKY_ORT_LIB")
        .ok_or_else(|| Failure::usage("set SEEKY_ORT_LIB to the ONNX Runtime library"))?;
    let dir = env_path("SEEKY_OCR_DIR")
        .ok_or_else(|| Failure::usage("set SEEKY_OCR_DIR to the OCR manifest directory"))?;
    let webgpu = env_path("SEEKY_WEBGPU_LIB");
    let mut warnings = Vec::new();
    if backend == OcrBackend::WebGpu && webgpu.is_none() {
        warnings.push(
            "SEEKY_WEBGPU_LIB is not set: --backend webgpu can only fall back to CPU".to_string(),
        );
    }
    let start = Instant::now();
    let engine = load_ocr(
        &ort,
        webgpu.as_deref(),
        &dir,
        cache,
        backend.policy(),
        measurements,
    )
    .map_err(|error| Failure::engine(error.to_string()))?;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1_000.0;
    // Record what the engine selected, not what was asked for: a provider
    // refusal falls back to CPU and the report must show it (SPEC-0012-R55).
    if backend != OcrBackend::Auto
        && let Some(descriptor) = engine.descriptor()
        && descriptor.provider.label() != backend.as_str()
    {
        warnings.push(format!(
            "requested --backend {} but the OCR session runs on {}",
            backend.as_str(),
            descriptor.provider.label()
        ));
    }
    Ok((engine, elapsed_ms, warnings))
}

/// Peak-RSS sampler thread (50 ms, the perf suite's interval).
struct PeakRss {
    stop: Arc<AtomicBool>,
    peak: Arc<AtomicU64>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl PeakRss {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let peak = Arc::new(AtomicU64::new(current_rss_bytes().unwrap_or(0)));
        let handle = {
            let (stop, peak) = (Arc::clone(&stop), Arc::clone(&peak));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if let Some(rss) = current_rss_bytes() {
                        peak.fetch_max(rss, Ordering::AcqRel);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            })
        };
        Self {
            stop,
            peak,
            handle: Some(handle),
        }
    }

    fn finish(mut self) -> u64 {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.peak.load(Ordering::Acquire)
    }
}

/// One recognized page: its wall-clock total, the engine's own detection and
/// recognition durations, and whether it produced text.
struct Recognized {
    /// Whole page, measured here so it is comparable across engines.
    page_ms: f64,
    /// Detector time the engine reported, in milliseconds.
    det_ms: Option<f64>,
    /// Recognizer time the engine reported, in milliseconds.
    rec_ms: Option<f64>,
    /// Whether the page produced any text.
    has_text: bool,
    /// The recognized text; written only for `--text-dir`.
    text: String,
}

fn recognize(engine: &dyn OcrEngine, label: &str, page: ImageInput<'_>) -> Result<Recognized> {
    let start = Instant::now();
    let text = engine
        .recognize_page_detailed(page, &CancelToken::new())
        .map_err(|error| Failure::engine(format!("{label}: {error}")))?;
    let page_ms = start.elapsed().as_secs_f64() * 1_000.0;
    let stages = text.stage_timings;
    Ok(Recognized {
        page_ms,
        det_ms: stages.map(|timings| timings.detection.as_secs_f64() * 1_000.0),
        rec_ms: stages.map(|timings| timings.recognition.as_secs_f64() * 1_000.0),
        has_text: !text.text.trim().is_empty(),
        text: text.text,
    })
}

/// The folder of `--text-dir`: empty and outside every Git repository, so that
/// no text is committed by accident or mixed with that of another run.
fn prepare_text_dir(dir: &Path) -> Result<()> {
    refuse_repository(dir, "--text-dir")?;
    let failure = |error: std::io::Error| Failure::usage(format!("--text-dir: {}", error.kind()));
    std::fs::create_dir_all(dir).map_err(failure)?;
    if std::fs::read_dir(dir).map_err(failure)?.next().is_some() {
        return Err(Failure::usage("--text-dir must be an empty folder"));
    }
    Ok(())
}

/// The text of one page, in a file named by its ordinal label.
fn write_page_text(dir: &Path, label: &str, text: &str) -> Result<()> {
    let name = format!("{}.txt", label.replace('/', "-"));
    std::fs::write(dir.join(name), text)
        .map_err(|error| Failure::report(format!("--text-dir: {label}: {}", error.kind())))
}

/// What the timed passes over the pages gave.
#[derive(Default)]
struct Passes {
    /// The measured pages.
    labels: Vec<String>,
    timings: StageTimings,
    /// Measured pages with text.
    with_text: usize,
    /// Why a file or a page is not measured.
    skipped: Vec<String>,
}

/// A discarded warm-up on the first page, then the timed passes. The raster time
/// and the skipped pages are those of the first pass, which also writes the text
/// of each page to `text_dir`, outside the timed part.
fn measure_pages(
    engine: &dyn OcrEngine,
    pages: &PageSet,
    repetitions: u64,
    text_dir: Option<&Path>,
) -> Result<Passes> {
    pages.walk(|label, decoded| {
        let Ok(page) = decoded else {
            return Ok(ControlFlow::Continue(()));
        };
        recognize(engine, &label, page.input())?;
        Ok(ControlFlow::Break(()))
    })?;
    let mut passes = Passes {
        skipped: pages.skipped.clone(),
        ..Passes::default()
    };
    for repetition in 0..repetitions {
        pages.walk(|label, decoded| {
            let first = repetition == 0;
            let page = match decoded {
                Ok(page) => page,
                Err(reason) => {
                    if first {
                        passes.skipped.push(format!("{label} skipped: {reason}"));
                    }
                    return Ok(ControlFlow::Continue(()));
                }
            };
            let measured = recognize(engine, &label, page.input())?;
            passes.timings.page_ms.push(measured.page_ms);
            if let (Some(det), Some(rec)) = (measured.det_ms, measured.rec_ms) {
                passes.timings.det_ms.push(det);
                passes.timings.rec_ms.push(rec);
            }
            if first {
                if let Some(dir) = text_dir {
                    write_page_text(dir, &label, &measured.text)?;
                }
                passes.timings.raster_ms.push(page.raster_ms);
                passes.with_text += usize::from(measured.has_text);
                passes.labels.push(label);
            }
            Ok(ControlFlow::Continue(()))
        })?;
        if passes.labels.is_empty() {
            return Err(no_page(&passes.skipped));
        }
    }
    Ok(passes)
}

/// The O2 window and what was measured inside it.
struct Window<L> {
    engine: Arc<dyn OcrEngine>,
    /// What `load` gave besides the engine.
    loaded: L,
    baseline_rss: u64,
    peak_rss: u64,
    passes: Passes,
}

/// The O2 window (SPEC-0009-R24): the baseline, the load of the engine, then
/// every page. No page is decoded before the baseline, so the memory of decoding
/// counts, next to the sessions, as it does in the application.
fn measure_window<L>(
    pages: &PageSet,
    repetitions: u64,
    text_dir: Option<&Path>,
    load: impl FnOnce() -> Result<(Arc<dyn OcrEngine>, L)>,
) -> Result<Window<L>> {
    let baseline_rss = current_rss_bytes().unwrap_or(0);
    let sampler = PeakRss::start();
    let (engine, loaded) = load()?;
    let passes = measure_pages(engine.as_ref(), pages, repetitions, text_dir)?;
    Ok(Window {
        engine,
        loaded,
        baseline_rss,
        peak_rss: sampler.finish(),
        passes,
    })
}

/// Optional search side for S2/S5 while OCR runs.
pub struct SearchSide {
    /// Engine over an existing `seeky-bench index` data directory.
    pub adapter: EngineAdapter,
    /// The search that this side measures (SPEC-0003-R43).
    pub system: seeky_eval::SystemInfo,
    /// Fixed dev query texts.
    pub queries: Vec<String>,
    /// Repetitions of the query set per condition.
    pub repetitions: u64,
}

impl SearchSide {
    /// Open the search side over an index of `seeky-bench index`. The record
    /// names what that index has read, not what this run could read.
    ///
    /// # Errors
    ///
    /// A directory without the metadata of an index, and a failure to open.
    pub fn open(
        data_dir: &Path,
        config: &RunConfig,
        queries: Vec<String>,
        repetitions: u64,
    ) -> Result<Self> {
        let index = engine::read_sidecar(&engine::sidecar_path(data_dir))?;
        let adapter = EngineAdapter::open(data_dir, config)?;
        let system = adapter.measured_system(config, None, index.readers)?.info;
        Ok(Self {
            adapter,
            system,
            queries,
            repetitions,
        })
    }
}

/// The time of each search, after one pass that is not timed.
fn run_queries(side: &SearchSide, active: Option<&AtomicBool>) -> Result<Vec<f64>> {
    let search_ms = |query: &str| -> Result<f64> {
        let request = SearchRequest {
            query: query.to_string(),
            limit: None,
            utc_offset_minutes: None,
            typing: false,
        };
        let start = Instant::now();
        side.adapter
            .final_list(&request, SearchOptions::default())?;
        Ok(start.elapsed().as_secs_f64() * 1_000.0)
    };
    let mut samples = Vec::new();
    for query in &side.queries {
        search_ms(query)?;
    }
    'outer: for _ in 0..side.repetitions {
        for query in &side.queries {
            if active.is_some_and(|flag| !flag.load(Ordering::Acquire)) {
                break 'outer;
            }
            samples.push(search_ms(query)?);
        }
    }
    Ok(samples)
}

/// Options for one OCR run.
pub struct OcrOptions {
    /// Page directory.
    pub pages: PathBuf,
    /// Output directory (results.json).
    pub output: PathBuf,
    /// Folder for the recognized text of public test pages; none by default.
    pub text_dir: Option<PathBuf>,
    /// Timed passes over the page set (a warm-up pass is discarded).
    pub repetitions: u64,
    /// Synthetic no-text pages for O4b.
    pub no_text: usize,
    /// Bootstrap and generator seed.
    pub seed: String,
    /// Execution provider the run asks for (`--backend`).
    pub backend: OcrBackend,
}

/// Run the OCR measurement and write `results.json` to `options.output`.
///
/// # Errors
///
/// A usage error for missing inputs or a refused text folder, a dataset error
/// for unreadable pages, or an engine error from the OCR runtime.
pub fn run(options: &OcrOptions, search: Option<SearchSide>) -> Result<serde_json::Value> {
    run_with(options, search, |cache, measurements| {
        load_engine(cache, options.backend, measurements)
    })
}

/// [`run`] with the load of the engine given: the engine, its load time, and its
/// warnings.
fn run_with(
    options: &OcrOptions,
    search: Option<SearchSide>,
    load: impl FnOnce(
        &Path,
        Option<&MeasurementTable>,
    ) -> Result<(Arc<dyn OcrEngine>, f64, Vec<String>)>,
) -> Result<serde_json::Value> {
    if let Some(dir) = &options.text_dir {
        prepare_text_dir(dir)?;
    }
    let rasterizers = DocumentRasterizers::new(env_path("SEEKY_PDFIUM_DLL"));
    let pages = PageSet::list(&options.pages, Arc::new(rasterizers))?;
    std::fs::create_dir_all(&options.output)
        .map_err(|error| Failure::report(format!("--output: {}", error.kind())))?;
    let cache = options.output.join(".ocr-cache");

    let measurements = search
        .as_ref()
        .map(|side| side.adapter.engine().provider_measurements());
    let text_dir = options.text_dir.as_deref();
    let window = measure_window(&pages, options.repetitions, text_dir, || {
        let (engine, load_ms, load_warnings) = load(&cache, measurements.as_ref())?;
        Ok((engine, (load_ms, load_warnings)))
    })?;
    let Window {
        engine,
        loaded: (load_ms, mut warnings),
        baseline_rss,
        peak_rss,
        passes,
    } = window;
    let Passes {
        labels,
        timings,
        with_text: transcribed,
        skipped,
    } = passes;
    warnings.splice(0..0, skipped);
    let added_rss = peak_rss.saturating_sub(baseline_rss);
    let seed_value = options
        .seed
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        });

    // O4b on the expanded synthetic no-text slice.
    let mut no_text_with_text = 0_usize;
    let mut no_text_ms = Vec::new();
    for page in synthetic_no_text_pages(options.no_text, seed_value) {
        let measured = recognize(engine.as_ref(), &page.label, page.input())?;
        no_text_ms.push(measured.page_ms);
        if measured.has_text {
            no_text_with_text += 1;
        }
    }
    let o4b_share = if options.no_text == 0 {
        None
    } else {
        Some(no_text_with_text as f64 / options.no_text as f64)
    };

    // S2/S5 while OCR runs on another thread (search on the caller's thread).
    let mut search_json = serde_json::Value::Null;
    let mut system = serde_json::Value::Null;
    if let Some(side) = search {
        system = json!(side.system);
        let idle = run_queries(&side, None)?;
        let active = Arc::new(AtomicBool::new(true));
        let worker = {
            let (engine, active) = (Arc::clone(&engine), Arc::clone(&active));
            std::thread::spawn(move || {
                let mut done = 0_u64;
                while active.load(Ordering::Acquire) {
                    // A page that fails was reported by the timed passes.
                    let walked = pages.walk(|label, decoded| {
                        if !active.load(Ordering::Acquire) {
                            return Ok(ControlFlow::Break(()));
                        }
                        if let Ok(page) = decoded
                            && recognize(engine.as_ref(), &label, page.input()).is_ok()
                        {
                            done += 1;
                        }
                        Ok(ControlFlow::Continue(()))
                    });
                    if walked.is_err() {
                        break;
                    }
                }
                done
            })
        };
        // Let the OCR loop reach steady state before timing.
        std::thread::sleep(Duration::from_millis(500));
        let during = run_queries(&side, Some(&active))?;
        active.store(false, Ordering::Release);
        let ocr_pages_during = worker.join().unwrap_or(0);
        side.adapter.shutdown()?;
        let idle_latency = latency_metrics(
            &idle,
            &format!("{}:idle", options.seed),
            BOOTSTRAP_RESAMPLES,
        )?;
        let during_latency = latency_metrics(
            &during,
            &format!("{}:ocr", options.seed),
            BOOTSTRAP_RESAMPLES,
        )?;
        let ratio = interference_ratio(&idle, &during, &options.seed, BOOTSTRAP_RESAMPLES)?;
        search_json = json!({
            "queries": side.queries.len(),
            "repetitions": side.repetitions,
            "idle_samples": idle.len(),
            "during_ocr_samples": during.len(),
            "ocr_pages_during": ocr_pages_during,
            "idle_latency_ms": idle_latency,
            "during_ocr_latency_ms": during_latency,
            "interference_ratio": ratio,
            "S2": { "budget_ms": S2_P95_MS, "p95_ms": during_latency.p95, "pass": during_latency.p95 <= S2_P95_MS },
            "S5": { "budget": S5_MAX_RATIO, "ratio": ratio.value, "pass": ratio.value <= S5_MAX_RATIO },
        });
    } else {
        warnings.push("S2/S5 not measured: no --data-dir search side".to_string());
    }

    let latency = latency_metrics(&timings.page_ms, &options.seed, BOOTSTRAP_RESAMPLES)?;
    let no_text_latency = if no_text_ms.is_empty() {
        serde_json::Value::Null
    } else {
        json!(latency_metrics(
            &no_text_ms,
            &format!("{}:no-text", options.seed),
            BOOTSTRAP_RESAMPLES
        )?)
    };
    let _ = std::fs::remove_dir_all(&cache);
    warnings.extend(timings.warnings());
    let provider = engine
        .descriptor()
        .map(|descriptor| descriptor.provider.label())
        .unwrap_or("unknown")
        .to_string();
    let result = json!({
        "schema_version": 1,
        "kind": "ocr-stage-b",
        "engine": {
            "id": engine.identity().engine_id(),
            "revision": engine.identity().engine_revision(),
            "backend": options.backend.as_str(),
            "provider": provider,
            "load_ms": load_ms,
        },
        "raster": {
            "dpi": OcrRunConfig::default().raster().dpi,
            "ms_per_page": timings.raster_ms,
        },
        "stages": timings.to_json(),
        "pages": {
            "count": labels.len(),
            "labels": labels,
            "with_text": transcribed,
            "repetitions": options.repetitions,
            "samples": timings.page_ms.len(),
            "latency_ms": latency,
        },
        "O1": { "budget_ms": O1_P95_MS, "p95_ms": latency.p95, "pass": latency.p95 <= O1_P95_MS },
        "O2": {
            "budget_bytes": O2_ADDED_RSS_BYTES,
            "baseline_rss_bytes": baseline_rss,
            "peak_rss_bytes": peak_rss,
            "added_rss_bytes": added_rss,
            "pass": added_rss <= O2_ADDED_RSS_BYTES,
            // Older records decoded every page before the baseline.
            "method": "pages decoded inside the window, one at a time",
            "note": "sessions loaded; the after-idle-unload sample is not taken by this harness",
        },
        "O4b": {
            "budget_share": O4B_MAX_SHARE,
            "images": options.no_text,
            "images_with_text": no_text_with_text,
            "share": o4b_share,
            "pass": o4b_share.map(|share| share <= O4B_MAX_SHARE),
            "latency_ms": no_text_latency,
            "slice": "synthetic: flat white/gray/black, low and heavy noise, gradients; fixed seed",
        },
        "O4a": { "measured": false, "reason": "the page set has no ground-truth transcription" },
        "search_during_ocr": search_json,
        "system": system,
        "warnings": warnings,
    });
    let bytes =
        serde_json::to_vec_pretty(&result).map_err(|error| Failure::report(error.to_string()))?;
    std::fs::write(options.output.join("results.json"), bytes)
        .map_err(|error| Failure::report(format!("results.json: {}", error.kind())))?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_engine::indexing::fake_ocr;
    use seeky_engine::indexing::ocr_benchmark::{PageRasterizer, RasterError, RasterRequest};
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Mutex, Weak};

    // SPEC-0003-R41, SPEC-0003-R43: the search side needs no OCR pack, and its
    // record takes the readers from the index, not from the run.
    #[test]
    fn the_search_side_runs_and_names_the_app_pipeline() {
        let folder = tempfile::tempdir().expect("temporary directory");
        let config = RunConfig {
            name: "lexical".into(),
            backend: "cpu".into(),
            semantic: false,
            measured_auto: false,
            ranking: None,
        };
        let queries = vec!["one".to_string(), "two".to_string()];
        let without_index = SearchSide::open(folder.path(), &config, queries.clone(), 3);
        let failure = without_index.err().expect("no index");
        assert!(failure.message.contains("INDEX_INCOMPATIBLE"));
        // No run of this test has an OCR pack, but the index says it had one.
        let readers = seeky_eval::IndexReaders {
            ocr: true,
            ..seeky_eval::IndexReaders::default()
        };
        let index = engine::IndexMetadata {
            schema_version: engine::SIDECAR_SCHEMA,
            corpus_id: "tiny".into(),
            corpus_hash: String::new(),
            code_enabled: false,
            config_hash: String::new(),
            models: Vec::new(),
            counts: engine::IndexCounts {
                documents: 0,
                chunks: 0,
            },
            timings: engine::IndexTimings { elapsed_ms: 0 },
            roots: Vec::new(),
            readers: readers.clone(),
        };
        engine::write_sidecar(&engine::sidecar_path(folder.path()), &index).expect("sidecar");
        let side = SearchSide::open(folder.path(), &config, queries, 3).expect("search side");
        let pipeline = side.system.pipeline.as_ref().expect("a pipeline");
        assert_eq!(pipeline.version, seeky_engine::PIPELINE_VERSION);
        assert_eq!(pipeline.readers, readers);
        assert_eq!(run_queries(&side, None).expect("samples").len(), 6);
    }

    #[test]
    fn ocr_command_parses_backend_flag_and_stage_timings() {
        // SPEC-0009-R14, SPEC-0012-R55: the harness can ask for CPU, WebGPU, or
        // the engine's measured `Auto`, and the request maps onto the same
        // provider policy the product resolves.
        assert_eq!(OcrBackend::parse("cpu").expect("cpu"), OcrBackend::Cpu);
        assert_eq!(
            OcrBackend::parse("webgpu").expect("webgpu"),
            OcrBackend::WebGpu
        );
        assert_eq!(OcrBackend::parse("auto").expect("auto"), OcrBackend::Auto);
        assert_eq!(OcrBackend::default(), OcrBackend::Auto);
        assert!(matches!(
            OcrBackend::Cpu.policy(),
            ProviderPolicy::Explicit(seeky_engine::ProviderKind::Cpu)
        ));
        assert!(matches!(
            OcrBackend::WebGpu.policy(),
            ProviderPolicy::Explicit(seeky_engine::ProviderKind::WebGpu)
        ));
        assert!(matches!(OcrBackend::Auto.policy(), ProviderPolicy::Auto));
        let error = OcrBackend::parse("openvino").expect_err("unknown backend");
        assert!(
            error
                .message
                .contains("--backend must be cpu, webgpu, or auto")
        );

        // The report separates raster, detection, and recognition. The product
        // engine reports one page-level duration (SPEC-0009-R8), so detection
        // and recognition are null with a warning, never a fabricated zero.
        let timings = StageTimings {
            raster_ms: vec![1.5, 2.5],
            det_ms: Vec::new(),
            rec_ms: Vec::new(),
            page_ms: vec![30.0, 40.0],
        };
        let json = timings.to_json();
        assert_eq!(json["raster_ms"], json!([1.5, 2.5]));
        assert!(json["det_ms"].is_null());
        assert!(json["rec_ms"].is_null());
        assert_eq!(json["page_ms"], json!([30.0, 40.0]));
        let warnings = timings.warnings();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with("stages.det_ms and stages.rec_ms unavailable"));

        // An engine that reports them renders arrays and no warning.
        let separated = StageTimings {
            det_ms: vec![10.0],
            rec_ms: vec![15.0],
            ..timings
        };
        assert_eq!(separated.to_json()["det_ms"], json!([10.0]));
        assert_eq!(separated.to_json()["rec_ms"], json!([15.0]));
        assert!(separated.warnings().is_empty());
    }

    #[test]
    fn synthetic_no_text_pages_are_deterministic_and_sized() {
        let first: Vec<Page> = synthetic_no_text_pages(9, 7).collect();
        let second: Vec<Page> = synthetic_no_text_pages(9, 7).collect();
        assert_eq!(first.len(), 9);
        for (left, right) in first.iter().zip(&second) {
            assert_eq!(left.rgb, right.rgb);
            assert_eq!(
                left.rgb.len(),
                (SYNTHETIC_WIDTH * SYNTHETIC_HEIGHT * 3) as usize
            );
        }
        // Kind 0 is flat white, kind 3 flat black.
        assert!(first[0].rgb.iter().all(|value| *value == 255));
        assert!(first[3].rgb.iter().all(|value| *value == 0));
        assert_eq!(first[8].label, "no-text-9");
    }

    /// A 1-bit BMP: 20 million pixels in 2.5 MB of file.
    fn write_large_picture(path: &Path, width: u32, height: u32) {
        let data = width.div_ceil(32) * 4 * height;
        let offset = 14 + 40 + 8_u32;
        let mut bytes = b"BM".to_vec();
        for value in [offset + data, 0, offset, 40, width, height] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        // One plane, one bit per pixel.
        bytes.extend_from_slice(&[1, 0, 1, 0]);
        for value in [0, data, 0, 0, 2, 0, 0, 0x00FF_FFFF_u32] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.resize((offset + data) as usize, 0xFF);
        std::fs::write(path, bytes).expect("write");
    }

    /// A grey TIFF of `pages` pages of 8 by 8 pixels.
    fn write_tiff(path: &Path, pages: u32) {
        const ENTRIES: u32 = 8;
        const PIXELS: u32 = 64;
        let directory = 2 + ENTRIES * 12 + 4;
        let mut bytes = b"II*\0".to_vec();
        bytes.extend_from_slice(&8_u32.to_le_bytes());
        for page in 0..pages {
            let start = 8 + page * (directory + PIXELS);
            let next = if page + 1 < pages {
                start + directory + PIXELS
            } else {
                0
            };
            bytes.extend_from_slice(&(ENTRIES as u16).to_le_bytes());
            // Width, length, bits, no compression, black is zero, the strip,
            // its rows, and its bytes.
            for (tag, value) in [
                (256_u16, 8),
                (257, 8),
                (258, 8),
                (259, 1),
                (262, 1),
                (273, start + directory),
                (278, 8),
                (279, PIXELS),
            ] {
                bytes.extend_from_slice(&tag.to_le_bytes());
                bytes.extend_from_slice(&4_u16.to_le_bytes());
                bytes.extend_from_slice(&1_u32.to_le_bytes());
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&next.to_le_bytes());
            bytes.resize(bytes.len() + PIXELS as usize, 200);
        }
        std::fs::write(path, bytes).expect("write");
    }

    fn application_pages(dir: &Path) -> Result<PageSet> {
        PageSet::list(dir, Arc::new(DocumentRasterizers::new(None)))
    }

    // SPEC-0009-R17, ADR-0107: the harness reads what the application reads.
    #[test]
    fn a_picture_above_the_recognition_limit_is_reduced_and_measured() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_large_picture(&dir.path().join("a.bmp"), 5_000, 4_000);
        let pages = application_pages(dir.path()).expect("pages");
        let reads = Arc::new(AtomicUsize::new(0));
        let engine = fake_ocr::counted("fake", "r1", Arc::clone(&reads));
        let passes = measure_pages(engine.as_ref(), &pages, 1, None).expect("measured");
        assert_eq!(passes.labels, ["image-1"]);
        assert!(passes.skipped.is_empty(), "{:?}", passes.skipped);
        assert_eq!(passes.with_text, 1);
        // The warm-up and one pass.
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        let limit = OcrRunConfig::default().raster().max_pixels_per_page;
        pages
            .walk(|_, decoded| {
                let page = decoded.expect("decoded").image;
                assert!(u64::from(page.width) * u64::from(page.height) <= u64::from(limit));
                Ok(ControlFlow::Break(()))
            })
            .expect("walk");
    }

    #[test]
    fn every_page_of_a_tiff_is_measured() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_tiff(&dir.path().join("a.tif"), 3);
        let pages = application_pages(dir.path()).expect("pages");
        let engine = fake_ocr::reading("fake", "r1");
        let passes = measure_pages(engine.as_ref(), &pages, 1, None).expect("measured");
        assert_eq!(
            passes.labels,
            ["image-1/page-1", "image-1/page-2", "image-1/page-3"]
        );
    }

    /// Three pages per document. Each render notes how many pages were
    /// recognized and how many are still alive.
    struct CountingRasterizers {
        reads: Arc<AtomicUsize>,
        live: Weak<()>,
        renders: Arc<Mutex<Vec<(usize, usize)>>>,
    }

    impl OcrRasterizers for CountingRasterizers {
        fn rasterizer(
            &self,
            _path: &Path,
        ) -> std::result::Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
            let pages = CountingRasterizers {
                reads: Arc::clone(&self.reads),
                live: Weak::clone(&self.live),
                renders: Arc::clone(&self.renders),
            };
            Ok((Arc::new(pages), 3))
        }
    }

    impl PageRasterizer for CountingRasterizers {
        fn page_count(&self) -> std::result::Result<u32, RasterError> {
            Ok(3)
        }

        fn render(
            &self,
            page: u32,
            request: &RasterRequest<'_>,
        ) -> std::result::Result<PageImage, RasterError> {
            // One count is the page set's own.
            let alive = self.live.strong_count() - 1;
            let reads = self.reads.load(Ordering::SeqCst);
            self.renders.lock().expect("lock").push((reads, alive));
            PageImage::new(
                page,
                2,
                2,
                vec![0; 12],
                request.dpi,
                request.preprocessing_version,
            )
        }
    }

    // SPEC-0009-R24: O2 counts the memory of decoding one page at a time.
    #[test]
    fn pages_are_decoded_inside_the_window_one_at_a_time() {
        let dir = tempfile::tempdir().expect("tempdir");
        for name in ["a.png", "b.png"] {
            std::fs::write(dir.path().join(name), b"not read").expect("write");
        }
        let live = Arc::new(());
        let (reads, renders) = (Arc::default(), Arc::default());
        let rasterizers = CountingRasterizers {
            reads: Arc::clone(&reads),
            live: Arc::downgrade(&live),
            renders: Arc::clone(&renders),
        };
        let listed = PageSet::list(dir.path(), Arc::new(rasterizers)).expect("pages");
        let pages = PageSet { live, ..listed };
        let window = measure_window(&pages, 2, None, || {
            assert!(renders.lock().expect("lock").is_empty(), "decoded before");
            Ok((fake_ocr::counted("fake", "r1", Arc::clone(&reads)), ()))
        })
        .expect("window");
        assert_eq!(window.passes.labels.len(), 6);
        // The warm-up, then two passes: each page is decoded after the page
        // before it was recognized and dropped.
        let expected: Vec<(usize, usize)> = (0..13).map(|render| (render, 0)).collect();
        assert_eq!(*renders.lock().expect("lock"), expected);
    }

    #[test]
    fn synthetic_no_text_pages_are_made_when_asked_for() {
        // A set made at once could not be this large.
        let mut pages = synthetic_no_text_pages(usize::MAX, 7);
        assert_eq!(pages.next().expect("a page").label, "no-text-1");
    }

    #[test]
    fn an_empty_directory_is_refused_without_naming_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = application_pages(dir.path())
            .err()
            .expect("empty dir fails");
        assert!(!error.message.contains(&dir.path().display().to_string()));
    }

    #[test]
    fn a_set_without_a_decodable_page_names_the_reasons_and_no_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("secret.pdf"), b"%PDF-1.4").expect("write");
        let only_pdf = application_pages(dir.path()).err().expect("no PDFium");
        assert!(
            only_pdf
                .message
                .contains("pdf-1 skipped: SEEKY_PDFIUM_DLL is not set")
        );
        std::fs::write(dir.path().join("hidden.png"), b"not a png").expect("write");
        let pages = application_pages(dir.path()).expect("one picture to try");
        let engine = fake_ocr::reading("fake", "r1");
        let error = measure_pages(engine.as_ref(), &pages, 3, None)
            .err()
            .expect("nothing to measure");
        assert_eq!(
            error.message,
            "--pages holds no decodable page: \
             pdf-1 skipped: SEEKY_PDFIUM_DLL is not set; image-1 skipped: Render"
        );
    }

    /// A run of the harness over `pages` with the stand-in engine.
    fn run_stand_in(pages: &Path, output: &Path, text_dir: Option<&Path>) -> Result<Value> {
        let options = OcrOptions {
            pages: pages.to_path_buf(),
            output: output.to_path_buf(),
            text_dir: text_dir.map(Path::to_path_buf),
            repetitions: 2,
            no_text: 0,
            seed: "seed".into(),
            backend: OcrBackend::Cpu,
        };
        run_with(&options, None, |_, _| {
            Ok((fake_ocr::reading("fake", "r1"), 0.0, Vec::new()))
        })
    }

    /// The names of the files of a folder, in order.
    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .expect("folder")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn text_of_a_page_is_written_only_when_asked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pages = dir.path().join("pages");
        std::fs::create_dir(&pages).expect("pages");
        write_large_picture(&pages.join("a.bmp"), 40, 40);
        let (quiet, loud) = (dir.path().join("quiet"), dir.path().join("loud"));
        let text = dir.path().join("text");

        let result = run_stand_in(&pages, &quiet, None).expect("run");
        assert_eq!(names(&quiet), ["results.json"]);
        assert_eq!(names(dir.path()), ["pages", "quiet"]);
        assert!(!result.to_string().contains("Fatura"));

        let result = run_stand_in(&pages, &loud, Some(&text)).expect("run");
        assert_eq!(names(&text), ["image-1.txt"]);
        let written = std::fs::read_to_string(text.join("image-1.txt")).expect("text");
        assert_eq!(
            written,
            "Fatura de energia eletrica com vencimento em dezembro"
        );
        assert_eq!(names(&loud), ["results.json"]);
        let report = std::fs::read_to_string(loud.join("results.json")).expect("report");
        assert!(!report.contains("Fatura"));
        assert!(!result.to_string().contains("Fatura"));
    }

    #[test]
    fn text_files_carry_no_file_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pages = dir.path().join("pages");
        std::fs::create_dir(&pages).expect("pages");
        write_large_picture(&pages.join("private-letter.bmp"), 40, 40);
        write_tiff(&pages.join("secret-invoice.tif"), 2);
        let text = dir.path().join("text");
        run_stand_in(&pages, &dir.path().join("out"), Some(&text)).expect("run");
        assert_eq!(
            names(&text),
            ["image-1.txt", "image-2-page-1.txt", "image-2-page-2.txt"]
        );
        // A page without text gives an empty file.
        write_page_text(&text, "pdf-2/page-1", "").expect("written");
        let empty = std::fs::read(text.join("pdf-2-page-1.txt")).expect("file");
        assert!(empty.is_empty());
    }

    #[test]
    fn a_text_folder_in_a_repository_or_with_files_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repository = dir.path().join("repository");
        std::fs::create_dir_all(repository.join(".git")).expect("repository");
        let used = dir.path().join("used");
        std::fs::create_dir(&used).expect("used");
        std::fs::write(used.join("image-1.txt"), "earlier").expect("write");
        let pages = dir.path().join("pages");
        std::fs::create_dir(&pages).expect("pages");
        write_large_picture(&pages.join("a.bmp"), 40, 40);

        for folder in [repository.join("text"), used] {
            let options = OcrOptions {
                pages: pages.clone(),
                output: dir.path().join("out"),
                text_dir: Some(folder),
                repetitions: 1,
                no_text: 0,
                seed: "seed".into(),
                backend: OcrBackend::Cpu,
            };
            // Refused before the engine is loaded.
            let failure = run_with(&options, None, |_, _| panic!("loaded")).expect_err("refused");
            assert_eq!(failure.code, 2);
            assert!(failure.message.contains("--text-dir"));
            assert!(!failure.message.contains(&dir.path().display().to_string()));
        }
        assert!(!dir.path().join("out").exists());
        assert!(!repository.join("text").exists());
    }

    #[test]
    fn ocr_backend_auto_resolves_provider_from_measurements() {
        use seeky_engine::indexing::ocr_benchmark::{
            EnergySample, EpSupplier, MEASUREMENT_SCHEMA_VERSION, ProviderId, ProviderKind,
            ProviderState, Workload, WorkloadMeasurement, WorkloadMetric,
        };

        let cpu_id = ProviderId::cpu();
        let webgpu_id = ProviderId {
            kind: ProviderKind::WebGpu,
            supplier: EpSupplier::Native,
            device_index: 0,
        };
        let providers = vec![
            ProviderAvailability {
                id: cpu_id,
                state: ProviderState::Eligible,
                driver_version: None,
                library_bytes: 0,
            },
            ProviderAvailability {
                id: webgpu_id,
                state: ProviderState::Eligible,
                driver_version: None,
                library_bytes: 1_024,
            },
        ];

        let record = |provider: ProviderId, items_per_second: f64| WorkloadMeasurement {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            provider,
            workload: Workload::Indexing,
            model_revision: "r1".to_string(),
            variant_id: "fp32".to_string(),
            ort_version: "1.20".to_string(),
            device_fingerprint: "dev".to_string(),
            driver_version: None,
            metric: WorkloadMetric::IndexingThroughput { items_per_second },
            peak_rss_bytes: None,
            energy: EnergySample::unavailable(),
            measured_at_unix_s: 1_700_000_000,
            spread: None,
            samples: 5,
            capped: false,
        };

        // Unmeasured Auto resolves explicitly to CPU (never raw Auto, never optimistic WebGPU).
        let empty = MeasurementTable::empty();
        assert_eq!(
            OcrBackend::Auto.resolve_policy("r1", "fp32", &providers, &empty),
            ProviderPolicy::Explicit(ProviderKind::Cpu)
        );

        // Measured WebGPU faster than CPU resolves Auto to Explicit(WebGpu).
        let webgpu_wins = MeasurementTable {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            records: vec![record(cpu_id, 1.0), record(webgpu_id, 3.0)],
            environment: None,
        };
        assert_eq!(
            OcrBackend::Auto.resolve_policy("r1", "fp32", &providers, &webgpu_wins),
            ProviderPolicy::Explicit(ProviderKind::WebGpu)
        );

        // Measured CPU faster than WebGPU keeps Auto on Explicit(Cpu).
        let cpu_wins = MeasurementTable {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            records: vec![record(cpu_id, 3.0), record(webgpu_id, 1.0)],
            environment: None,
        };
        assert_eq!(
            OcrBackend::Auto.resolve_policy("r1", "fp32", &providers, &cpu_wins),
            ProviderPolicy::Explicit(ProviderKind::Cpu)
        );

        // Explicit policies pass through regardless of measurements.
        assert_eq!(
            OcrBackend::Cpu.resolve_policy("r1", "fp32", &providers, &webgpu_wins),
            ProviderPolicy::Explicit(ProviderKind::Cpu)
        );
        assert_eq!(
            OcrBackend::WebGpu.resolve_policy("r1", "fp32", &providers, &empty),
            ProviderPolicy::Explicit(ProviderKind::WebGpu)
        );
    }
}
