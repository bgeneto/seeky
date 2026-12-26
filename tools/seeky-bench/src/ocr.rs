//! `seeky-bench ocr`: the OCR Stage B measurement (WP-3.8 slice 5,
//! SPEC-0009-R23/R24; methodology §5.4 O1, O2, O4b and §5.1 S2/S5 while OCR
//! runs).
//!
//! It drives the product OCR engine (`seeky-infer`'s PP-OCRv6 det+rec through
//! `ModelRegistry::load_ocr_engine`) on a directory of page inputs (PNG, JPEG,
//! WebP, and PDFs rasterized through the same PDFium path the OCR step uses at
//! the provisional 300 DPI), and optionally measures hybrid search latency on an
//! existing index while OCR runs on another thread.
//!
//! Inputs may be private documents. Nothing about them is written: no file
//! name, no path, no recognized text. Pages are labelled by ordinal only, and
//! the report carries counts and timings.
//!
//! Development inputs, read by the harness (never by a release engine):
//! `SEEKY_ORT_LIB`, `SEEKY_WEBGPU_LIB`, `SEEKY_OCR_DIR`, and `SEEKY_PDFIUM_DLL`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use seeky_engine::indexing::ocr_benchmark::{
    CancelToken, ImageDecodeCaps, ImageInput, MeasurementTable, OcrEngine, OcrRasterConfig,
    PageRasterizer, PdfiumRasterizer, ProviderAvailability, decode_image_file, load_ocr,
    resolve_ocr_policy,
};
use seeky_engine::{ProviderPolicy, SearchOptions, SearchRequest};
use serde_json::{Value, json};

use crate::engine::{self, EngineAdapter};
use crate::environment::RunConfig;

use crate::perf::platform::current_rss_bytes;
use crate::perf::stats::{interference_ratio, latency_metrics};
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

/// One decoded page held in memory (pixels never logged).
pub struct Page {
    /// Ordinal label, e.g. `pdf-2/page-3` or `image-1`.
    pub label: String,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// RGB8 pixels.
    pub rgb: Vec<u8>,
}

impl Page {
    fn input(&self) -> ImageInput<'_> {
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
#[must_use]
pub fn synthetic_no_text_pages(count: usize, seed: u64) -> Vec<Page> {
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
    (0..count)
        .map(|index| {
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
        .collect()
}

/// Load every supported page under `dir` (sorted by file name, names never
/// recorded). Returns the pages and the per-page raster/decode times.
fn load_pages(dir: &Path, pdfium: Option<&Path>) -> Result<(Vec<Page>, Vec<f64>, Vec<String>)> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|error| Failure::dataset(format!("--pages cannot be read: {}", error.kind())))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect();
    entries.sort();
    let mut pages = Vec::new();
    let mut raster_ms = Vec::new();
    let mut warnings = Vec::new();
    let (mut images, mut pdfs) = (0_usize, 0_usize);
    let config = OcrRasterConfig::provisional();
    for path in entries {
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        match extension.as_str() {
            "png" | "jpg" | "jpeg" | "webp" => {
                images += 1;
                let start = Instant::now();
                let bytes = std::fs::read(&path).map_err(|error| {
                    Failure::dataset(format!("image {images} unreadable: {}", error.kind()))
                })?;
                match decode_image_file(&bytes, &ImageDecodeCaps::provisional()) {
                    Ok(document) => {
                        raster_ms.push(start.elapsed().as_secs_f64() * 1_000.0);
                        pages.push(Page {
                            label: format!("image-{images}"),
                            width: document.width,
                            height: document.height,
                            rgb: document.rgb,
                        });
                    }
                    Err(error) => warnings.push(format!("image-{images} skipped: {error:?}")),
                }
            }
            "pdf" => {
                pdfs += 1;
                let Some(library) = pdfium else {
                    warnings.push(format!("pdf-{pdfs} skipped: SEEKY_PDFIUM_DLL is not set"));
                    continue;
                };
                let rasterizer = PdfiumRasterizer::new(library.to_path_buf(), path.clone());
                let count = match rasterizer.page_count() {
                    Ok(count) => count,
                    Err(error) => {
                        warnings.push(format!("pdf-{pdfs} skipped: {error:?}"));
                        continue;
                    }
                };
                for page in 1..=count {
                    let start = Instant::now();
                    match rasterizer.render(page, &config.request()) {
                        Ok(image) => {
                            raster_ms.push(start.elapsed().as_secs_f64() * 1_000.0);
                            pages.push(Page {
                                label: format!("pdf-{pdfs}/page-{page}"),
                                width: image.width,
                                height: image.height,
                                rgb: image.rgb.clone(),
                            });
                        }
                        Err(error) => {
                            warnings.push(format!("pdf-{pdfs}/page-{page} skipped: {error:?}"));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if pages.is_empty() {
        return Err(Failure::dataset("--pages holds no decodable page"));
    }
    Ok((pages, raster_ms, warnings))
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
}

fn recognize(engine: &dyn OcrEngine, page: &Page) -> Result<Recognized> {
    let start = Instant::now();
    let text = engine
        .recognize_page_detailed(page.input(), &CancelToken::new())
        .map_err(|error| Failure::engine(format!("{}: {error}", page.label)))?;
    let page_ms = start.elapsed().as_secs_f64() * 1_000.0;
    let stages = text.stage_timings;
    Ok(Recognized {
        page_ms,
        det_ms: stages.map(|timings| timings.detection.as_secs_f64() * 1_000.0),
        rec_ms: stages.map(|timings| timings.recognition.as_secs_f64() * 1_000.0),
        has_text: !text.text.trim().is_empty(),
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
/// A usage error for missing inputs, a dataset error for unreadable pages, or
/// an engine error from the OCR runtime.
pub fn run(options: &OcrOptions, search: Option<SearchSide>) -> Result<serde_json::Value> {
    let pdfium = env_path("SEEKY_PDFIUM_DLL");
    let (pages, raster_ms, mut warnings) = load_pages(&options.pages, pdfium.as_deref())?;
    std::fs::create_dir_all(&options.output)
        .map_err(|error| Failure::report(format!("--output: {}", error.kind())))?;
    let cache = options.output.join(".ocr-cache");

    // O2 baseline: pages are already decoded, so only OCR adds from here.
    let measurements = search
        .as_ref()
        .map(|side| side.adapter.engine().provider_measurements());
    let baseline_rss = current_rss_bytes().unwrap_or(0);
    let sampler = PeakRss::start();
    let (engine, load_ms, load_warnings) =
        load_engine(&cache, options.backend, measurements.as_ref())?;
    warnings.extend(load_warnings);

    // Warm-up pass on the first page (discarded), then the timed passes.
    recognize(engine.as_ref(), &pages[0])?;
    let mut page_ms = Vec::new();
    let mut det_ms = Vec::new();
    let mut rec_ms = Vec::new();
    let mut transcribed = 0_usize;
    for repetition in 0..options.repetitions {
        for page in &pages {
            let measured = recognize(engine.as_ref(), page)?;
            page_ms.push(measured.page_ms);
            if let (Some(det), Some(rec)) = (measured.det_ms, measured.rec_ms) {
                det_ms.push(det);
                rec_ms.push(rec);
            }
            if repetition == 0 && measured.has_text {
                transcribed += 1;
            }
        }
    }
    let peak_rss = sampler.finish();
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
        let measured = recognize(engine.as_ref(), &page)?;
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
            let pages: Vec<Page> = pages
                .iter()
                .map(|page| Page {
                    label: page.label.clone(),
                    width: page.width,
                    height: page.height,
                    rgb: page.rgb.clone(),
                })
                .collect();
            std::thread::spawn(move || {
                let mut done = 0_u64;
                while active.load(Ordering::Acquire) {
                    for page in &pages {
                        if !active.load(Ordering::Acquire) {
                            break;
                        }
                        if recognize(engine.as_ref(), page).is_ok() {
                            done += 1;
                        }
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

    let latency = latency_metrics(&page_ms, &options.seed, BOOTSTRAP_RESAMPLES)?;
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
    let timings = StageTimings {
        raster_ms: raster_ms.clone(),
        det_ms: det_ms.clone(),
        rec_ms: rec_ms.clone(),
        page_ms: page_ms.clone(),
    };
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
        "raster": { "dpi": OcrRasterConfig::provisional().dpi, "ms_per_page": raster_ms },
        "stages": timings.to_json(),
        "pages": {
            "count": pages.len(),
            "labels": pages.iter().map(|page| page.label.clone()).collect::<Vec<_>>(),
            "with_text": transcribed,
            "repetitions": options.repetitions,
            "samples": page_ms.len(),
            "latency_ms": latency,
        },
        "O1": { "budget_ms": O1_P95_MS, "p95_ms": latency.p95, "pass": latency.p95 <= O1_P95_MS },
        "O2": {
            "budget_bytes": O2_ADDED_RSS_BYTES,
            "baseline_rss_bytes": baseline_rss,
            "peak_rss_bytes": peak_rss,
            "added_rss_bytes": added_rss,
            "pass": added_rss <= O2_ADDED_RSS_BYTES,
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
        let first = synthetic_no_text_pages(9, 7);
        let second = synthetic_no_text_pages(9, 7);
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

    #[test]
    fn load_pages_rejects_an_empty_directory_without_naming_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = load_pages(dir.path(), None).err().expect("empty dir fails");
        assert!(!error.message.contains(&dir.path().display().to_string()));
    }

    #[test]
    fn load_pages_skips_a_pdf_without_pdfium_and_a_corrupt_image() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.pdf"), b"%PDF-1.4").expect("write");
        std::fs::write(dir.path().join("b.png"), b"not a png").expect("write");
        assert!(load_pages(dir.path(), None).is_err());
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
