# 2026-12-01 — OCR: Stage B on the product engine (U1 slice 5)

| Field | Value |
|---|---|
| Work package / spec | WP-3.8 / SPEC-0009, ADR-0049 |
| Hypothesis | The PP-OCRv6 tiny CPU pack that ADR-0049 made the default meets O1–O4 on CPU and keeps search inside S2/S5 while it runs |
| Gate(s) | O1, O2, O3, O4 (O4b measured, O4a not measurable here), S2 and S5 while OCR runs |
| Decision | ADR-0049 confirmed for 1.0 with two misses reported: O2 by 6 %, and S2/S5 under a continuous unthrottled OCR load (D-0183) |
| Commit | `cebe33b` (`seeky-bench` built from a clean tree) |
| Config hash | OCR `SessionConfig::default()` (what `Engine::load_installed_ocr` uses); search side `b0-poc-cpu` |
| Hardware tier | T2 (Windows 11 workstation, CPU-only OCR; the GPU was idle) |

## 1. Setup

- **Pages**: 4 maintainer-supplied pages (2 images, 2 single-page PDFs) from a
  local folder. They are private: no file name, path, or recognized text is
  recorded anywhere; the harness labels them `image-1`, `image-2`,
  `pdf-1/page-1`, `pdf-2/page-1`. PDFs are rasterized by the bundled PDFium at
  `OcrRasterConfig::provisional()` (300 DPI); raster time per page is
  8.9–85.8 ms and is not part of O1.
- **O4b slice**: 200 synthetic no-text pages (1240 × 1754; flat white, gray,
  black, low and heavy noise, gradients) from a fixed seed.
- **Engine**: `ocr/ppocrv6-tiny`, revision `2ba1506c-2612ab37` (the pack the
  `stable` manifest pins), loaded through `ModelRegistry::load_ocr_engine` with
  `SessionConfig::default()`, as the app does. Load time 90 ms.
- **Search side** (S2/S5): the `sdc-s` index from the batch sweep (8,110
  documents, 8,344 passages), 100 queries × 3 repetitions idle, then the same
  while an OCR thread loops over the pages.
- **Command** (environment: `SEEKY_ORT_LIB`, `SEEKY_OCR_DIR`,
  `SEEKY_PDFIUM_DLL`, `SEEKY_MODEL_DIR` set to the staged runtime, the installed
  pack, the bundled PDFium, and the deployed embedder):

  ```powershell
  seeky-bench ocr --pages <page-dir> --output docs\benchmarks\results\2026-12-01-u1-ocr-stage-b `
    --repetitions 5 --no-text 200 --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-cpu.json `
    --data-dir <sdc-s index> --queries 100 --search-repetitions 3
  ```

## 2. Results

All numbers are from [`results.json`](results.json); the CIs are percentile
bootstraps over the timed samples.

| Gate | Budget | Measured | 95 % CI | Verdict |
|---|---:|---:|---|---|
| O1 page p95 (CPU) | ≤ 2.0 s | 550.1 ms (20 timed pages, warm-up discarded) | 503.8–553.6 ms | **Pass** |
| O2 peak RSS added by OCR | ≤ 1.0 GB | 1,064,210,432 B (1.064 GB; baseline 90.7 MB, peak 1,154.9 MB) | single run | **Miss (+6.4 %)** |
| O3 CPU OCR pack download | ≤ 150 MB | 6,288,120 B (runtime already in the default set, delta 0) | exact | **Pass** |
| O4a inserted-word rate (clean slice) | ≤ 0.5 % | not measured: the pages have no ground-truth transcription | — | **Not measured** |
| O4b no-text pages producing text | ≤ 1 % | 0 / 200 (0 %) | exact | **Pass** |
| S2 p95 while OCR runs | ≤ 120 ms | 138.9 ms (idle 76.2 ms) | 131.3–148.4 ms | **Miss** |
| S5 interference ratio | ≤ 1.5 | 1.82 | 1.70–1.97 | **Miss** |

Page latency p50 is 403.5 ms; all four pages produced text. O4b latency on a
blank page is 114.3 ms p95. 43 OCR pages ran during the 300 contended queries.

## 3. Analysis

- **O1** passes with a 3.6× margin on this CPU; the tier T1 rerun belongs to
  the T1-emulated wave and is not claimed here.
- **O2** is OCR alone: the baseline is taken after the pages are decoded and
  before the engine loads, and the search side's embedder loads later. The peak
  is the detector's activations at `page_max_side` 2000 plus the ONNX Runtime
  CPU arena. Lowering the detector size would cut it, but without ground truth
  the quality cost cannot be measured, so nothing was tuned.
- **S2/S5** measure the worst case: the harness runs OCR back to back on a
  normal-priority thread with the default intra-op threads, while the product's
  OCR step runs inside the semantic lane, one file at a time, under the
  governor. The ratio is therefore an upper bound for the app, but the miss is
  real for this load and is reported as one.
- Threats to validity: 4 pages is a tiny page set, so O1 is indicative only; the
  O2 figure is one run; the search side shares the machine with nothing else
  (quiet window: one idle MCP helper process was resident).

## 4. Decision and follow-ups

ADR-0049 stands for 1.0: PP-OCRv6 tiny stays the default OCR pack. The misses
are recorded, not hidden (D-0183): O2 at 1.064 GB and S2/S5 under unthrottled
OCR. No locked budget changes. Follow-ups after 1.0: run OCR sessions with a
bounded intra-op thread count and the CPU arena off, then re-measure O2 and S5;
measure O4a on a page set with ground-truth transcriptions.

SPEC-0009-R23 and R24 stay **Open**: R23 because S2/S5 miss under this load,
and R24 because it asks for T1 CPU-only at background priority and an O2 sample
after the idle unload, which this T2 run at normal priority did not take.

## 5. Reproduction

Build `seeky-bench` at `cebe33b` in release, set the four environment variables
above, and run the command. The page folder is not distributable; any
4-page set reproduces the method but not these numbers.
