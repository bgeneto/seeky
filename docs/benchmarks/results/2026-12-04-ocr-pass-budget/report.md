# 2026-12-04 - OCR pass budget: before/after on a synthetic image-only page set (S4.5)

| Field | Value |
|---|---|
| Work package / spec | WP-3.8 / SPEC-0009, [ADR-0060](../../../adr/0060-incremental-ocr-passes.md) |
| Hypothesis | A 10,000 ms pass budget commits the first pages about every 10 s while total OCR wall time per file stays within noise of the unbudgeted pass |
| Gate | ADR-0060: time to the first committed page, total OCR wall time per file, pages rasterized per file |
| Decision | Keep `ocr.max_pass_ms = 10_000`; no follow-up ADR. The field image-only PDF confirmation stays queued (private corpus) |
| Code | `636170c0` (S4.4 + S3.5); the benchmark test is added by this report's commit |
| Config | `ppocrv6-tiny` revision `2ba1506c-2612ab37`, ONNX Runtime 1.32.0, CPU EP, `OcrRunConfig::default()` with the tested `max_pass_ms` |
| Hardware tier | T2 (Windows 11 workstation, CPU-only OCR) |

## 1. Setup

- **Page set**: one deterministic 1,200 x 1,600 RGB8 page with 24 lines of
  en/pt text in Arial 34 px, repeated over 24 page slots. The page is rendered
  once outside the repository and fed to the pass as raw RGB, so rasterization
  is not timed and no user document, file name, or recognized text is read or
  written. The reproducible synthetic page is the stand-in for an image-only
  PDF set; the field PDF set remains a maintainer check because it is private.
- **Pass**: the product `OcrPass` with `max_pages_per_pass = 500` (the cap is
  inactive at 24 pages), a real `ppocrv6-tiny` engine, an in-memory
  `OcrProvenanceStore` that records each commit instant, and the default
  `GovernorMode::Default`.
- **Before**: `max_pass_ms = 120_000` (the pre-change behavior: one pass over
  all pages, one commit). **After**: `max_pass_ms = 10_000` (the provisional
  default); the pass is resumed until `Ocred`.
- **Page latency**: `seeky-bench ocr` on the same PNG measured O1 p95
  1,668.5 ms (1 page, 1 repetition, 0/1 no-text pages), so the 24-page pass
  takes about 40 s. This page is denser than the field scans, so the page
  latency is conservative.
- **Command** (manual, `hw-tests`; environment: `SEEKY_ORT_LIB`,
  `SEEKY_OCR_DIR`, `SEEKY_OCR_PAGE_RAW`):

  ```powershell
  cargo test -p seeky-engine --features hw-tests --test ocr_pass_budget_hw -- --ignored --nocapture
  seeky-bench ocr --pages <page-dir> --output <dir> --repetitions 1 --no-text 1
  ```

## 2. Results

All numbers are one run per arm from [`results.json`](results.json); the
page source and provenance store are deterministic.

| Metric | Before (120 s cap) | After (10 s budget) | Change |
|---|---:|---:|---:|
| Time to first commit | 41,483 ms | 10,351 ms | **-75.0 % (4.0x earlier)** |
| Total OCR wall time | 41,483 ms | 41,443 ms | -40 ms (-0.1 %) |
| Commits | 1 | 4 | +3 |
| Passes | 1 | 4 | +3 |
| Pages rendered | 24 | 24 | 0 (each page once) |

## 3. Analysis

- **Time to first commit.** The budgeted pass commits after the sixth page at
  10.35 s; the unbudgeted pass commits once at 41.48 s. The 10 s target is
  met, and the first commit lands four times earlier.
- **Total wall time.** Four transactions instead of one cost 40 ms (0.1 %),
  inside the run-to-run noise of a 41 s pass. The budget does not regress
  total OCR time on this set.
- **No repeated work.** Both arms render 24 pages for 24 candidates. The
  resume cursor folds the committed pages, so the four budgeted passes do not
  re-rasterize or re-OCR a page.
- **Default confirmed.** The provisional 10,000 ms default fits this workload;
  no follow-up ADR raises it or restores the page cap as the bound.
- **Threats to validity.** The page set is synthetic and repeated, the run is
  CPU-only, and each arm ran once, so there is no confidence interval. The
  field image-only PDF set (private, different page density and PDF
  rasterization) stays in the maintainer queue; its result may refine the
  default but is not expected to reverse the commit-cadence effect.

## 4. Decision and follow-ups

ADR-0060's 10,000 ms default and the 500-page ceiling stand. The
`ocr_pass_budget_hw` test is the reproducible benchmark; the maintainer
queue's OCR/provider item runs it and the field PDF set on the RTX 3090
workstation before the 1.0 release candidate.
