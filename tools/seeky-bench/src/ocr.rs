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
//! `SEEKY_ORT_LIB`, `SEEKY_OCR_DIR`, and `SEEKY_PDFIUM_DLL`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use seeky_core::{CancelToken, ImageInput, OcrEngine, SessionConfig};
use seeky_extract::{
    ImageDecodeCaps, OcrRasterConfig, PageRasterizer, PdfiumRasterizer, decode_image_file,
};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};
use serde_json::json;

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

fn load_engine(cache: &Path) -> Result<(Arc<dyn OcrEngine>, f64)> {
    let ort = env_path("SEEKY_ORT_LIB")
        .ok_or_else(|| Failure::usage("set SEEKY_ORT_LIB to the ONNX Runtime library"))?;
    let dir = env_path("SEEKY_OCR_DIR")
        .ok_or_else(|| Failure::usage("set SEEKY_OCR_DIR to the OCR manifest directory"))?;
    let start = Instant::now();
    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort,
            cache_dir: cache.to_path_buf(),
            webgpu_library_path: None,
        },
        Arc::new(seeky_core::NoopEventSink),
    )
    .map_err(|error| Failure::engine(error.to_string()))?;
    let manifest = registry
        .inspect_manifest(&dir, false)
        .map_err(|error| Failure::engine(error.to_string()))?;
    let engine = registry
        .load_ocr_engine(&manifest, &SessionConfig::default())
        .map_err(|error| Failure::engine(error.to_string()))?;
    Ok((engine, start.elapsed().as_secs_f64() * 1_000.0))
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

fn recognize(engine: &dyn OcrEngine, page: &Page) -> Result<(f64, bool)> {
    let start = Instant::now();
    let text = engine
        .recognize_page_detailed(page.input(), &CancelToken::new())
        .map_err(|error| Failure::engine(format!("{}: {error}", page.label)))?;
    Ok((
        start.elapsed().as_secs_f64() * 1_000.0,
        !text.text.trim().is_empty(),
    ))
}

/// Optional search side for S2/S5 while OCR runs.
pub struct SearchSide {
    /// Engine over an existing `seeky-bench index` data directory.
    pub adapter: crate::engine::EngineAdapter,
    /// Fixed dev query texts.
    pub queries: Vec<String>,
    /// Repetitions of the query set per condition.
    pub repetitions: u64,
}

fn run_queries(side: &SearchSide, active: Option<&AtomicBool>) -> Result<Vec<f64>> {
    let mut samples = Vec::new();
    for query in &side.queries {
        side.adapter
            .engine()
            .search(&seeky_engine::SearchRequest {
                query: query.clone(),
                limit: None,
            })
            .map_err(|error| Failure::engine(error.to_string()))?;
    }
    'outer: for _ in 0..side.repetitions {
        for query in &side.queries {
            if active.is_some_and(|flag| !flag.load(Ordering::Acquire)) {
                break 'outer;
            }
            let start = Instant::now();
            side.adapter
                .engine()
                .search(&seeky_engine::SearchRequest {
                    query: query.clone(),
                    limit: None,
                })
                .map_err(|error| Failure::engine(error.to_string()))?;
            samples.push(start.elapsed().as_secs_f64() * 1_000.0);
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
    let baseline_rss = current_rss_bytes().unwrap_or(0);
    let sampler = PeakRss::start();
    let (engine, load_ms) = load_engine(&cache)?;

    // Warm-up pass on the first page (discarded), then the timed passes.
    recognize(engine.as_ref(), &pages[0])?;
    let mut page_ms = Vec::new();
    let mut transcribed = 0_usize;
    for repetition in 0..options.repetitions {
        for page in &pages {
            let (ms, has_text) = recognize(engine.as_ref(), page)?;
            page_ms.push(ms);
            if repetition == 0 && has_text {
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
        let (ms, has_text) = recognize(engine.as_ref(), &page)?;
        no_text_ms.push(ms);
        if has_text {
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
    if let Some(side) = search {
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
    let result = json!({
        "schema_version": 1,
        "kind": "ocr-stage-b",
        "engine": {
            "id": engine.identity().engine_id(),
            "revision": engine.identity().engine_revision(),
            "session": "SessionConfig::default()",
            "load_ms": load_ms,
        },
        "raster": { "dpi": OcrRasterConfig::provisional().dpi, "ms_per_page": raster_ms },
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
}
