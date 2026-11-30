# 2026-11-30 — extraction wiring: the structured extractor by default (WP-3.4)

| Field | Value |
|---|---|
| Work package / spec | WP-3.4 / SPEC-0008-R2, R6, R8 |
| Hypothesis | The structured extractor indexes the formats the as-built text facade skipped (ODT, RTF, EPUB, EML, and the data/markup family) with no regression for the formats it already read; lexical quality on `sdc-v1` dev should rise because more judged documents are present. |
| Gate(s) | Extraction fidelity (report-owned), I1, I3, R3; the non-Latin non-regression slice (P5) is an inspection result here, not a claimed budget |
| Decision | **Wiring accepted for review.** With the `seeky-extract` decoder fixed (PR #112), the structured path indexes all ten supported `sdc-s` document formats and loses none: 5,589 → 8,110 documents, no format regresses, the non-Latin slice is 0.2519 → 0.2943, and the weighted primary is +7.17 points [4.56, 9.90]. The T1 fidelity/truncation report and the PDF slice remain follow-ups. |
| Commit | before: `992d573de50f3797ad4a407a53c824f0585d133d` (clean, post-fix `main`, as-built engine); after: `a135d1c80bca5ff431f98e321c8067f1ec95badc` (clean, this branch) |
| Config hash | lexical `949e84a49d16d50f09243ad16b64fd494c3c5141799d1311e845ccf5f2fdf693` in both runs |
| Hardware tier | **dev machine** (not T1-emulated; no quiet window, no CPU affinity or memory cap) |

## 1. Setup

- **Corpus:** `sdc-s`, corpus hash `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` (the hash `sdc-v1` targets). The git-ignored tree was reached through a directory junction; it is not committed.
- **Documents:** 9,000 document files across the Appendix A formats exercised by the generator plus 50 scanned images; 1,000 source files are present and gated off (`index.code_indexing` off).
- **PDFium:** absent in both runs, so the PDF slice (840 documents) is not measured; it is the same condition as the B0 baseline and not part of this change.
- **Decoder:** both runs use the post-#112 decoder (control characters counted on decoded text), so the proof isolates the engine wiring: the as-built engine and the structured engine read the same Greek/Cyrillic/Arabic text as text.
- **Queries:** `sdc-v1` `dev` only, 322 of the 360 committed dev queries; the 38 `code_search` queries are out of scope while code indexing is off. The same 322 queries are used in both runs.
- **System:** the lexical configuration `tools/seeky-bench/configs/b0-poc-lexical.json` (`backend: cpu`, `semantic: false`); filename + BM25 fused by RRF, document layer and dedupe off, snippets on. Both runs use the same configuration hash.
- **Before:** a clean worktree of post-fix `main` (`992d573`, as-built single-text facade and the as-built `supported_ext` list).
- **After:** this branch (`a135d1c`): `InProcessExtraction` is the engine default and the scan/ingress tables come from `seeky_core::SUPPORTED_EXTENSIONS`. `SEEKY_CHUNK_PROFILE` is unset in both runs, so the deployed chunker is unchanged.

### Exact commands

```powershell
# before (clean worktree of post-fix main at 992d573, still the as-built engine)
$env:SEEKY_BENCH_ROOT = "<baseline-worktree>"
seeky-bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir <work>\before2\sdc-s-lexical --output <work>\before2\index
seeky-bench eval --corpus sdc-s --split dev --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir <work>\before2\sdc-s-lexical `
  --output <work>\before2\quality-lexical-dev --judgment-set sdc-v1 --require-clean

# after (this branch at a135d1c)
$env:SEEKY_BENCH_ROOT = "<this-worktree>"
seeky-bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir <work>\after2\sdc-s-lexical --output <work>\after2\index
seeky-bench eval --corpus sdc-s --split dev --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir <work>\after2\sdc-s-lexical `
  --output <work>\after2\quality-lexical-dev --judgment-set sdc-v1 --require-clean

seeky-bench compare `
  --baseline <work>\before2\quality-lexical-dev\results.json `
  --candidate <work>\after2\quality-lexical-dev\results.json `
  --output <work>\compare2 --seed seeky-eval-v1
```

## 2. Results (dev machine)

### 2.1 Coverage per format

| Format | Corpus documents | As-built indexed | Structured indexed | Δ |
|---|---:|---:|---:|---:|
| txt | 1,478 | 1,478 | 1,478 | 0 |
| md | 1,328 | 1,328 | 1,328 | 0 |
| html | 803 | 803 | 803 | 0 |
| docx | 771 | 771 | 771 | 0 |
| pptx | 613 | 613 | 613 | 0 |
| xlsx | 596 | 596 | 596 | 0 |
| rtf | 634 | 0 | 634 | **+634** |
| odt | 629 | 0 | 629 | **+629** |
| epub | 631 | 0 | 631 | **+631** |
| eml | 627 | 0 | 627 | **+627** |
| pdf | 840 | 0 | 0 | 0 (no PDFium in either run) |
| png | 50 | 0 | 0 | 0 (scanned image, unsupported) |
| **total** | **9,000** | **5,589** | **8,110** | **+2,521** |

Every supported non-PDF document is indexed: `8,110` is exactly `9,000 − 840 PDF − 50 PNG`. Passages: **5,829 → 8,344** (+2,515). Index time: **10,184 ms → 17,282 ms** on this dev machine; the after run extracts 2,521 more documents and is not a T1-emulated budget claim.

The four newly indexed formats are the intended change (ODT, RTF, EPUB, EML; the as-built `supported_ext` list dropped them). The `txt`/`md`/`html` rows are unchanged, including the 1,164 Greek documents that the earlier draft (before #112) lost.

### 2.2 Quality (`sdc-v1` dev, document level, 322 queries)

| Run | Weighted nDCG@10 | Macro nDCG@10 | pt | en | cross-lingual | other | non-Latin non-regression |
|---|---:|---:|---:|---:|---:|---:|---:|
| As-built (`992d573`, post-fix) | 0.2504 | 0.2639 | 0.2334 | 0.3100 | 0.0094 | 0.3921 | 0.2519 |
| Structured (`a135d1c`) | 0.3222 | 0.3331 | 0.3338 | 0.3666 | 0.0025 | 0.5109 | **0.2943** |

Paired difference for the weighted primary: **+7.17 points, 95 % CI [4.56, +9.90]**, `p = 0.0001`, significant under Holm correction (`compare`, seed `seeky-eval-v1`). The gain is confounded by the four newly indexed formats; the non-Latin slice is no longer zero and rose, while the cross-lingual slice fell from 0.0094 to 0.0025 (both values are near zero; it is not a claimed gate). The wiring itself loses no format, which is the claim this report supports.

## 3. Blocker resolution

The earlier draft of this branch (before (`f4173c9`) → draft (`74ca4aa`)) lost 1,164 Greek `txt`/`md`/`html` documents and drove the non-Latin slice to 0.0000: `seeky-extract`'s binary test counted raw bytes `0x7F..=0x9F`, which are UTF-8 continuation bytes, so Greek/Cyrillic/Arabic/Hebrew text was refused as `Binary`.

That was fixed in `crates/seeky-extract` by PR #112 (merge `df3da38`, record `992d573`): NULs are counted on the raw bytes, control characters are counted on the decoded text (excluding tab/newline/CR), and Greek/Cyrillic/Arabic/Hebrew fixtures plus a real-binary regression test cover both sides. This report's two runs both use that decoder; the Greek documents are back and real binaries are still rejected. The engine wiring did not change in the fix.

## 4. Decision and follow-ups

- **Wiring accepted for review; no default outside the reviewed PR.** The structured extractor is the engine default only when this branch merges. ADR-0044 records that default and authorizes the smoke re-baseline; SPEC-0008 specifies the structured path and ADR-0024 specifies the code opt-in.
- **Follow-ups:**
  1. WP-3.4 fidelity/truncation report on T1 (this dev-machine run is coverage and direction only).
  2. PDFium in the measured lexical path (840 PDFs) before the `sdc-m` scale gate.
  3. `sdc-smoke` re-baseline through the `smoke-rebaseline` label (the structured text changes every smoke ranking).
  4. `hybrid-cpu` golden re-capture on a machine with the local embedder, ONNX Runtime and PDFium; the lexical baseline 2 is captured here.
  5. R16's analyzer-change half waits on a store/engine analyzer API; the R21 token estimate is already wired and tested.
  6. The `index.code_indexing` enable/disable toggle remains with WP-7.6; this lane implements classification and the off-gate.

## 5. Reproduction

- Committed artifacts: [`summary-data.json`](summary-data.json) (the numbers above, generated from the two sidecars and result files), [`index-before.json`](index-before.json), [`index-after.json`](index-after.json), [`quality-before.json`](quality-before.json), [`quality-after.json`](quality-after.json), [`compare.json`](compare.json).
- The `sdc-s` tree, the data directories, and the `seeky-bench` binary are outside the repository; the corpus hash and the two commits identify the evaluated inputs.
- No `test` split, qrels `test` file, or exposure ledger was read.
