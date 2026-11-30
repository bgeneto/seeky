# 2026-11-30 — extraction wiring: the structured extractor by default (WP-3.4)

| Field | Value |
|---|---|
| Work package / spec | WP-3.4 / SPEC-0008-R2, R6, R8 |
| Hypothesis | The structured extractor indexes the formats the as-built text facade skipped (ODT, RTF, EPUB, EML, and the data/markup family) with no regression for the formats it already read; the lexical quality on `sdc-v1` dev should rise because more judged documents are present. |
| Gate(s) | Extraction fidelity (report-owned), I1, I3, R3; the non-Latin non-regression slice (P5) is an inspection result here, not a claim |
| Decision | **Blocked — do not merge the extractor switch yet.** The engine wiring and its tests are green, but `seeky-extract`'s binary test refuses Greek (and other non-Latin) UTF-8 text, so 1,164 `sdc-s` text documents regress from the as-built path and the non-Latin slice drops to 0.0000. The extractor fix is a separate `seeky-extract` change (see §3). |
| Commit | before: `f4173c97a14d318563eefa1b71be6d7be01dd0d9` (clean); after: `74ca4aae8ee022345d9db412c038d8f8b9a527c3` (clean) |
| Config hash | lexical `949e84a49d16d50f09243ad16b64fd494c3c5141799d1311e845ccf5f2fdf693` in both runs |
| Hardware tier | **dev machine** (not T1-emulated; no quiet window, no CPU affinity or memory cap) |

## 1. Setup

- **Corpus:** `sdc-s`, corpus hash `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` (the hash `sdc-v1` targets). The git-ignored tree was reached through a directory junction; it is not committed.
- **Documents:** 9,000 document files across the Appendix A formats exercised by the generator plus 50 scanned images; 1,000 source files are present and gated off (`index.code_indexing` off).
- **PDFium:** absent in both runs, so the PDF slice is not measured; this is the same condition as the B0 baseline and not part of this change.
- **Queries:** `sdc-v1` `dev` only, 322 of the 360 committed dev queries; the 38 `code_search` queries are out of scope while code indexing is off. The 322 queries are the same set for both runs.
- **System:** the lexical configuration `tools/seeky-bench/configs/b0-poc-lexical.json` (`backend: cpu`, `semantic: false`); filename + BM25 fused by RRF, document layer and dedupe off, snippets on. Both runs use the same configuration hash.
- **Before:** the as-built engine at `f4173c9`, whose extraction is the single-text facade and whose scan uses the as-built `supported_ext` list.
- **After:** the structured in-process extractor (`InProcessExtraction`) as the engine default at `74ca4aa`; `SEEKY_CHUNK_PROFILE` is unset in both runs, so the deployed chunker is unchanged.

### Exact commands

```powershell
# before (baseline worktree at f4173c9)
$env:SEEKY_BENCH_ROOT = "<baseline-worktree>"
seeky-bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir <work>\before\sdc-s-lexical --output <work>\before\index
seeky-bench eval --corpus sdc-s --split dev --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir <work>\before\sdc-s-lexical `
  --output <work>\before\quality-lexical-dev --judgment-set sdc-v1 --require-clean

# after (this branch at 74ca4aa)
$env:SEEKY_BENCH_ROOT = "<this-worktree>"
seeky-bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir <work>\after\sdc-s-lexical --output <work>\after\index
seeky-bench eval --corpus sdc-s --split dev --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir <work>\after\sdc-s-lexical `
  --output <work>\after\quality-lexical-dev --judgment-set sdc-v1 --require-clean

seeky-bench compare `
  --baseline <work>\before\quality-lexical-dev\results.json `
  --candidate <work>\after\quality-lexical-dev\results.json `
  --output <work>\compare --seed seeky-eval-v1
```

## 2. Results (dev machine)

### 2.1 Coverage per format

| Format | Corpus documents | As-built indexed | Structured indexed | Δ |
|---|---:|---:|---:|---:|
| txt | 1,478 | 1,478 | 867 | **-611** |
| md | 1,328 | 1,328 | 798 | **-530** |
| html | 803 | 803 | 780 | **-23** |
| docx | 771 | 771 | 771 | 0 |
| pptx | 613 | 613 | 613 | 0 |
| xlsx | 596 | 596 | 596 | 0 |
| rtf | 634 | 0 | 634 | **+634** |
| odt | 629 | 0 | 629 | **+629** |
| epub | 631 | 0 | 631 | **+631** |
| eml | 627 | 0 | 627 | **+627** |
| pdf | 840 | 0 | 0 | 0 (no PDFium in either run) |
| png | 50 | 0 | 0 | 0 (scanned image, unsupported) |
| **total** | **9,000** | **5,589** | **6,946** | **+1,357** |

Passages: **5,829 → 7,180** (+1,351). Index time: **11,422 ms → 15,852 ms** on this dev machine; the after run extracts 1,357 more documents, and the number is not a T1-emulated budget claim.

The four newly indexed formats are the intended change (ODT, RTF, EPUB, EML; the as-built `supported_ext` list dropped them). The three text-family losses are **not** intended: every lost document is Greek UTF-8 text (611 `txt`, 530 `md`, 23 `html`), refused as `ExtractError::Binary` by `seeky-extract`. That is the blocker in §3.

### 2.2 Quality (`sdc-v1` dev, document level, 322 queries)

| Run | Weighted nDCG@10 | Macro nDCG@10 | pt | en | cross-lingual | other | non-Latin non-regression |
|---|---:|---:|---:|---:|---:|---:|---:|
| As-built (`f4173c9`) | 0.2504 | 0.2639 | 0.2334 | 0.3100 | 0.0094 | 0.3921 | 0.2519 |
| Structured (`74ca4aa`) | 0.3158 | 0.3110 | 0.3424 | 0.3319 | 0.0025 | 0.5293 | **0.0000** |

Paired difference for the weighted primary: **+6.53 points, 95 % CI [3.83, +9.34]**, `p = 0.0001`, significant under Holm correction (`compare`, seed `seeky-eval-v1`). The gain is confounded by the four newly indexed formats; the cross-lingual and non-Latin rows show the cost of the extractor bug, so this is **not** a quality claim for the wiring until the regression is fixed and the run repeats.

## 3. Blocker: `seeky-extract` rejects non-Latin UTF-8 as `Binary`

- **Where:** `crates/seeky-extract/src/read.rs`, `decode()`: the control-byte test counts raw bytes in `0x01..=0x08 | 0x0B | 0x0E..=0x1F | 0x7F..=0x9F`. In UTF-8, bytes `0x80..=0xBF` are continuation bytes; Greek U+0370–U+03FF encodes as `0xCE`/`0xCF` plus a continuation byte, and many fall in `0x80..=0x9F`, so ordinary Greek text exceeds the 2 % threshold and returns `ExtractError::Binary`.
- **Reproduction:** any Greek `sdc-s` document, for example the `σημειώσεις/**/*.txt` family, through `InProcessExtraction::extract(..)` returns `Err(ExtractError::Binary)`; the as-built facade decoded the same bytes as text. The same byte-range rule affects Cyrillic, Arabic, Hebrew, and any script whose UTF-8 continuation bytes land in `0x80..=0x9F`.
- **Impact measured:** 1,164/9,000 `sdc-s` documents (611 `txt`, 530 `md`, 23 `html`), and the non-Latin non-regression slice 0.2519 → 0.0000. This is a P5 multilingual-first regression, not a wiring trade-off.
- **Suggested fix (owned by `seeky-extract`):** run the control check on the decoded `String` (`char::is_control` excluding `\n`, `\r`, `\t`), or exclude `0x80..=0xBF` and the multi-byte lead range from the raw-byte control set while keeping the NUL-ratio check on raw bytes. Add a Greek/Cyrillic unit case and a Latin-1 control-byte regression case.
- **Why this branch does not fix it:** AGENTS.md §4 and the lane brief make `crates/seeky-extract` read-only for this worker; the fix must land in that crate, then this report and the goldens are re-run.

## 4. Decision and follow-ups

- **No default change yet.** The engine wiring is implemented and its tests pass, but merging it as-is would drop the 1,164 non-Latin text documents and regress P5. The branch is a draft PR.
- **Follow-ups:**
  1. Fix the `seeky-extract` binary test (owner: `seeky-extract`), with a Greek/Cyrillic fixture and a Latin-1 control case.
  2. Re-run the two index runs and the `sdc-v1` dev eval; then re-capture the `sdc-smoke` gate through the `smoke-rebaseline` label (the structured text changes every smoke ranking) and the `hybrid-cpu` snapshot on a machine with the local embedder and PDFium.
  3. Re-capture the WP-3.4 fidelity/truncation report on T1; this dev-machine run is coverage and direction only.
  4. Add PDFium to the measured lexical path (PDF is 840 documents, unchanged here) before any `sdc-m` scale gate.
  5. The `index.code_indexing` enable/disable toggle remains with WP-7.6; this lane implements the classification and the off-gate only.

## 5. Reproduction

- Committed artifacts: [`summary-data.json`](summary-data.json) (the numbers above, generated from the two sidecars and result files), [`index-before.json`](index-before.json), [`index-after.json`](index-after.json), [`quality-before.json`](quality-before.json), [`quality-after.json`](quality-after.json), [`compare.json`](compare.json).
- The `sdc-s` tree, the data directories, and the `seeky-bench` binary are outside the repository; the corpus hash and the two commits identify the evaluated inputs.
- No `test` split, qrels `test` file, or exposure ledger was read.
