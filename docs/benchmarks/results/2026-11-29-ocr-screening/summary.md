# 2026-11-29 — OCR: Stage 0 paper screen and Stage A screening

| Field | Value |
|---|---|
| Work package / spec | WP-2.11 (screening report; feeds WP-3.8). No spec: the report is the deliverable. |
| Hypothesis | At most four OCR candidates per tier (CPU default, GPU opt-in) survive a licence/name/format screen and a reference-runtime quality screen with enough evidence to justify a Stage B ONNX port. |
| Gate(s) | O4 (hallucination) as a Stage A hard gate. O1-O3 are Stage B budgets and are **not** claimed here. Retrieval impact is reported as a proxy. |
| Decision | **No default selected (by design).** WP-2.11 names finalists per tier; the CPU default OCR model, the GPU pack yes/no, and their ADR belong to WP-3.8. |
| Commit | the commit that adds this report |
| Config hash | not applicable: no engine config is exercised in Stage A |
| Hardware tier | T2-class workstation, CPU-only reference runtimes. Per-page times are context, not evidence: the host was shared with the WP-2.6 (8 threads) and WP-2.7 lanes. |

## 1. Setup

### 1.1 Stage 0: licence, name, and format screen

Every row of [candidates §5](../../candidates.md#5-ocr) was re-checked at its
source on **2026-11-29**: exact repository name, open weights, `LICENSE`,
revision SHA, size, declared languages, and the path to ONNX Runtime or a
reference runtime. Rows whose licence is not clearly ADR-0022-allowed, or whose
supplemental terms are not cleared, are excluded with a reason and were not run.

### 1.2 Stage A: screening set and protocol

- **Set:** the frozen public-domain OCR pages that WP-0.6 created
  (`tools/model-export` `prepare-ocr`): 8 English + 8 Portuguese A4 pages at
  300 dpi rendered from Project Gutenberg texts with DejaVu Serif 2.37, plus 4
  blank pages for the no-text slice. The exact ground truth is the rendered
  text, so CER/WER need no human transcription. `dev` only; the `test` split is
  never opened.
- **Reference runtimes:** PP-OCRv6 through RapidOCR on ONNX Runtime; Windows
  `Windows.Media.Ocr` through the `winsdk` projection; Florence-2 through its
  published fp32 split graphs (the pinned transformers 5 stack cannot load the
  model's remote code). Weights are pinned by revision.
- **Caching:** transcripts are cached by `(candidate, revision, variant,
  input_sha256)` in the external workspace, in the same layout as
  `tools/model-export` Stage A. A repeat run reuses the cache and loads no
  model; the offline guard refuses the network unless `--allow-download` is
  passed for the fetch. The final scoring pass in §1.3 runs without it, which is
  the offline proof.
- **Metrics:** CER/WER after NFC and whitespace normalization, reported
  diacritic-sensitive and diacritic-insensitive; inserted-word rate on the clean
  slice and the share of no-text pages that produce text (O4); over-generation
  (a transcript longer than twice its reference); determinism (a second run over
  a page must produce identical text).
- **Retrieval impact:** a document-level nDCG@10 / Recall@10 proxy. Queries are
  deterministic known-item 4-token phrases taken from the ground truth and
  anchored on a token that occurs in exactly one page, so the ground-truth
  ceiling is 1.0; documents are the candidate's cached OCR text; the ranker is
  BM25 (k1 1.2, b 0.75); the metric is `metrics.ndcg_at_k`, the same discount
  formula `seeky-eval` uses. This is a **proxy**: the scanned-document query
  slice with judged qrels does not exist yet (methodology §2.5, WP-3.4), so
  Stage B/C must recompute retrieval impact with `seeky-eval` on that slice.

### 1.3 Commands

```powershell
$python = "$env:LOCALAPPDATA\seeky-dev\wp06\venv\Scripts\python.exe"
$workspace = "$env:LOCALAPPDATA\seeky-dev\wp211\wp211"   # outside every Git worktree
$env:PYTHONPATH = "tools/model-export/src"

# Windows.Media.Ocr needs the Windows Runtime projection, which the shared
# bake-off environment does not carry: install the pinned MIT helper
# environment and point the driver at it. The adapter script itself is committed
# at tools/model-export/tools/winrt_ocr_adapter.py and is the default.
py -3.11 -m venv "$env:LOCALAPPDATA\seeky-dev\wp211\venv-winocr"
& "$env:LOCALAPPDATA\seeky-dev\wp211\venv-winocr\Scripts\python.exe" `
    -m pip install -r tools/model-export/requirements-winrt.txt
$env:SEEKY_OCR_WINRT_PYTHON = "$env:LOCALAPPDATA\seeky-dev\wp211\venv-winocr\Scripts\python.exe"

# 1. CPU tier: PP-OCRv6 det+rec (RapidOCR/ORT) and Windows.Media.Ocr.
& $python -m seeky_model_export.cli --workspace $workspace ocr-screen `
    --candidates ppocrv6-tiny,ppocrv6-medium,windows-media-ocr --threads 4 --allow-download

# 2. Florence-2 (fp32 split graphs, greedy, fixed "<OCR>" prompt, 1,024-token bound).
& $python -m seeky_model_export.cli --workspace $workspace ocr-screen `
    --candidates florence2-base,florence2-large --threads 4 --force --repeat-pages 1 --allow-download

# 3. Final scoring pass: every candidate from cache, network refused, tables written.
& $python -m seeky_model_export.cli --workspace $workspace ocr-screen `
    --candidates ppocrv6-tiny,ppocrv6-medium,windows-media-ocr,florence2-base,florence2-large `
    --threads 4 --tables docs/benchmarks/results/2026-11-29-ocr-screening/tables.md
```

## 2. Results

### Stage 0 registry and Stage A coverage

| Candidate | Tier | Revision | Licence | Runtime path | Stage A |
|---|---|---|---|---|---|
| PP-OCRv6 tiny det + rec | cpu-default | `2ba1506c/2612ab37` | Apache-2.0 | rapidocr | ran |
| PP-OCRv6 medium det + rec | cpu-default | `61323801/50c7eaca` | Apache-2.0 | rapidocr | ran |
| Windows.Media.Ocr (en-US, pt-BR packs) | cpu-default | `winrt-api-1` | OS component (no redistribution) | winrt | ran |
| Florence-2 base | cpu-default | `5ca5edf5bd017b9919c05d08aebef5e4c7ac3bac` | MIT | florence-onnx | ran |
| Florence-2 large | gpu-opt-in | `21a599d414c4d928c9032694c424fb94458e3594` | MIT | florence-onnx | ran |
| PaddleOCR-VL 1.5 | gpu-opt-in | `1e5216083435c7851caad5d691ef55aab81b5949` | Apache-2.0 | transformers | not run |
| MiniCPM-OCR 1.0 | gpu-opt-in | `883ca368d17335b9ce5aa6fef4d000ef0684fcaa` | Apache-2.0 | transformers | not run |
| DeepSeek-OCR | gpu-opt-in | `9f30c71f441d010e5429c532364a86705536c53a` | MIT | transformers | not run |

### Stage 0 exclusions

| Candidate | Licence | Reason | Authority |
|---|---|---|---|
| ocria-1 / ocria-nano-1 | Custom OCRia Model and Code License | revenue/funding limits plus a competing-OCR/product restriction; not an ADR-0022-allowed license | ADR-0022; candidates.md section 5 |
| oxr-1.0 | OXR License (Apache-2.0 plus commercial/use restrictions) | revenue/funding limits plus a competing hosted-API restriction | ADR-0022; candidates.md section 5 |
| gety-ocr-v0 | proprietary, encrypted | not usable or redistributable; no weights to run or port | ADR-0022 |
| dots.ocr | MIT plus supplemental use policy | review-only: the supplemental agreement is not cleared by the maintainer, so it stays out of the candidate portfolio | approved seed list in the WP-2.11 brief; ADR-0022 |
| olmocr-7b-0825 | Apache-2.0 | 8.292B English-only ceiling probe: no Portuguese support and outside both tiers' size limit (Stage 0 kill rule) | methodology section 8.2 |
| tesseract-5 | Apache-2.0 | licence allowed, but its own C/C++ engine is not installed on this screening host: priced under the runtime-cost rule, no Stage A run | ADR-0019 runtime-cost rule; methodology section 8.3 |
| ocrs | MIT / Apache-2.0 | pure-Rust RTen engine without a Python reference runtime: priced under the runtime-cost rule, no Stage A run | ADR-0019 runtime-cost rule; methodology section 8.3 |

### Stage A text quality and hallucination

| Candidate | Pages | CER | CER (diacritic-insensitive) | WER | Inserted-word rate (clean) | No-text pages with output | Over-generation | Deterministic |
|---|---|---|---|---|---|---|---|---|
| PP-OCRv6 tiny det + rec | 20 (full screening set) | 0.70% | 0.69% | 3.92% | 0.00% | 0/4 | 0 | True |
| PP-OCRv6 medium det + rec | 20 (full screening set) | 0.57% | 0.57% | 3.06% | 0.00% | 0/4 | 0 | True |
| Windows.Media.Ocr (en-US, pt-BR packs) | 20 (full screening set) | 0.65% | 0.64% | 3.32% | 0.00% | 0/4 | 0 | True |
| Florence-2 base | 20 (full screening set) | 43.81% | 43.12% | 66.96% | 0.05% | 4/4 | 0 | True |
| Florence-2 large | 3 (bounded probe subset) | 46.94% | 46.72% | 64.98% | 0.00% | 0/1 | 0 | True |

### Stage A retrieval impact (document nDCG@10 / Recall@10)

| Candidate | Queries | nDCG@10 | Recall@10 | Baseline nDCG@10 | Delta nDCG@10 |
|---|---|---|---|---|---|
| PP-OCRv6 tiny det + rec | 32 | 1.000 | 1.000 | 1.000 | +0.000 |
| PP-OCRv6 medium det + rec | 32 | 1.000 | 1.000 | 1.000 | +0.000 |
| Windows.Media.Ocr (en-US, pt-BR packs) | 32 | 1.000 | 1.000 | 1.000 | +0.000 |
| Florence-2 base | 32 | 0.897 | 1.000 | 1.000 | -0.103 |
| Florence-2 large | 4 | 1.000 | 1.000 | 1.000 | +0.000 |

**Reading the tables.**

- **Stage 0 registry.** Five of the eight Stage 0 survivors ran; the three
  GPU-tier VLMs are listed as *not run* with the reasons in §3. Revisions are the
  upstream repository SHAs (PP-OCRv6 pairs are detector/recognizer revisions
  joined by `/`).
- **Text quality.** The CPU tier is a tie on this slice: the spread between
  PP-OCRv6 tiny, PP-OCRv6 medium, and `Windows.Media.Ocr` is a few hundredths of
  a CER point. Diacritic-insensitive CER barely moves for any of them, which says
  the accents survive. Florence-2 is an order of magnitude worse and for a
  structural reason: its output/reference word ratio is 0.75 (base) and 0.49
  (large probe), i.e. it stops at the token bound and the missing text counts as
  deletions.
- **Hallucination.** The clean-slice inserted-word rate is zero for every
  candidate except Florence-2 base (0.05 %, under the 0.5 % target). The no-text
  column is the one that separates them: the CPU tier returns nothing on all four
  blank pages, Florence-2 base returns text on all four, and Florence-2 large
  returns none on the one blank page in its probe.
- **Retrieval impact.** The proxy saturates at the ceiling for every CPU-tier
  candidate: all 32 anchored queries still find their page, so it cannot rank
  them — that is the expected result, not a measurement failure, and it is why
  the proxy is screening evidence only. It still catches the failing model:
  Florence-2 base loses 0.10 nDCG. Florence-2 large shows 1.000 on its probe,
  which is an artefact of ranking over two documents and must not be read as
  parity with the CPU tier.
- **Determinism.** Every candidate reproduced its repeated page byte for byte
  (`deterministic: True`), including the two VLM rows.

Per-page times (4 threads, contended host — context only, **not** an O1 claim):
PP-OCRv6 tiny 1.34 s, `Windows.Media.Ocr` 0.46 s, PP-OCRv6 medium 13.7 s,
Florence-2 base 9.9 s, Florence-2 large 48.2 s. They are recorded per page in
the cache metadata, not in this table.

## 3. Analysis

**CPU default tier.** The two PP-OCRv6 sizes and `Windows.Media.Ocr` are within
a few tenths of a point of each other on this clean synthetic slice: every one
keeps CER below 1 % and WER below 4 %, returns no text on all four blank pages,
and reproduces its first page byte for byte. Diacritic-sensitive and
diacritic-insensitive CER barely differ, which is what a Latin dictionary that
carries the Portuguese accents should look like, and the `pt-BR` language pack
gives `Windows.Media.Ocr` the same property. What separates them is not this
slice but what WP-3.8 measures: download and RSS (6.2 MB for tiny — det 1.78 MB
plus rec 4.46 MB — 138.6 MB for medium, and zero for the OS API), and platform
coverage (`Windows.Media.Ocr` is Windows-only, so it can be a challenger on
Windows but never the cross-platform default). Medium's CER gain over tiny is
about a tenth of a point, inside the 8-pages-per-language noise, so Stage B
should carry both through the quantization matrix before choosing — and
138.6 MB of a 150 MB O3 budget leaves almost no room for a runtime delta, which
is itself an argument for tiny as the default and medium as the quality
fallback.

**Florence-2.** Both sizes fail as *page-level* OCR. The `<OCR>` task emits only
half to three quarters of the reference word count before the frozen 1,024-token
bound stops it, so deletions dominate CER and the family lands an order of
magnitude above the CPU tier. This is a task/model mismatch rather than a harness
fault: Florence-2 is an element-level text spotter, and WP-0.6 already found it
outside the CPU tier on speed alone. It stays out of the GPU pack for the same
reason: the truncation would follow it to a GPU, and the base model's blank-page
output (below) would travel too.

**Hallucination (O4).** PP-OCRv6 and `Windows.Media.Ocr` insert no words on the
clean slice and produce no text on any of the four blank pages, so both O4
criteria pass with room. Florence-2 base fails the second one outright: it
emitted text on **all four** blank pages (inserted-word rate 0.05 %, below the
0.5 % clean threshold, but 100 % of no-text images producing text against a 1 %
target). That is a hard-gate failure independent of its CER, and it is the
clearest Stage A kill in this screen. Florence-2 large produced no text on the
single blank page in its probe, so the family is not even consistent across
sizes. Either way, four blank pages cannot decide a 1 % threshold — the smallest
non-zero share is 25 % — and the degraded-scan slice that would actually stress
hallucination (partial pages, photos, bleed-through) does not exist yet. Both
need a larger no-text slice in Stage B.

**Retrieval impact.** The proxy behaves as intended: the anchored queries give a
ground-truth ceiling of 1.0, the CPU-tier candidates sit on it, and Florence loses the most — its truncated transcripts drop the rare tokens
the queries are anchored on. The absolute numbers are only comparable *within*
this table; they are screening evidence, not SDC nDCG.

**Threats to validity.** The set is 16 rendered pages of one font at one
resolution plus 4 blank pages: no noise, skew, JPEG artefacts, tables, forms,
multi-column layout, handwriting, or phone photos. Every page is dense prose
from Project Gutenberg, so a model tuned for receipts or forms is not
represented fairly. Page counts are small: per-page CER differences under a
point are inside the noise of 8 pages per language.

**Host contention (recorded, not a budget claim).** The WP-2.6 Stage A lane held
eight worker threads on the same 20-core host for the whole screen, and WP-2.7
ran beside it. Per-page times above were taken under that load and are
2-4x what a quiet host gives; they are context for sequencing, never an O1
claim. O1 is a Stage B measurement on T1.

**Deviations.**

1. **GPU-tier quality screen is incomplete.** None of the three GPU-tier
   finalists was run. PaddleOCR-VL 1.5's `transformers` path is element-level:
   its processor caps input at 1,003,520 pixels while a screening page is
   2,480 x 3,508 = 8,700,560 pixels, and the card's example bound is 512 new
   tokens against a page that needs roughly twice that, so a page-level number
   from that path would measure the harness, not the model. Page-level use needs
   the vendor pipeline (layout detection plus per-region VLM calls) and a
   serving stack. MiniCPM-OCR 1.0's reference runtime is an SDK
   (`minicpmvocr`) that additionally needs a PP-DocLayout model and a vLLM or
   llama.cpp server, and its card declares en/zh only. DeepSeek-OCR is 3.336B:
   at 4 CPU threads on a contended host its first dense page exceeds the
   methodology §8.2 one-hour timebox. All three stay finalists for WP-3.8, which
   measures them on the reference GPU.
2. **Retrieval impact is a Python proxy** over BM25 and anchored phrase queries,
   not `seeky-eval` over a judged scanned-document slice, because that slice
   does not exist yet (§1.2, and the proposed decision-log entry in §4).
3. **Florence-2 runs on its fp32 ONNX graphs**, not PyTorch, because the pinned
   transformers 5 stack cannot load the model's remote code. fp32 is the
   reference precision, and the decode loop is the one WP-0.6 preregistered.
4. **`Windows.Media.Ocr` needs a helper environment.** The adapter script is
   committed (`tools/model-export/tools/winrt_ocr_adapter.py`) and the pinned
   MIT `winsdk==1.0.0b10` requirement is `tools/model-export/requirements-winrt.txt`;
   only `SEEKY_OCR_WINRT_PYTHON` has to point at that environment, because the
   shared bake-off environment does not carry a Windows Runtime projection. The
   OS build was 10.0.26200.
5. **No Tesseract and no `ocrs` run.** Neither engine is installed; both
   licences are allowed, so they are priced under the ADR-0019 runtime-cost rule
   instead (§4, "screened out").

## 4. Decision and follow-ups

No default OCR model and no ADR: WP-3.8 owns both. WP-2.11 delivers finalists.

**CPU default tier (3 finalists).** PP-OCRv6 tiny (det + rec), PP-OCRv6 medium
(det + rec), and `Windows.Media.Ocr`. The two PP-OCRv6 sizes are one family with
one integration path, so WP-3.8 can carry both through the quantization matrix
without a second porting effort. `Windows.Media.Ocr` is the zero-download
challenger: it is only ever a Windows-only option, so it cannot be the
cross-platform default, but it is cheap enough to measure beside the pack and it
sets the quality bar a shipped model must beat.

**GPU opt-in tier (3 finalists, unmeasured quality).** PaddleOCR-VL 1.5,
DeepSeek-OCR, and MiniCPM-OCR 1.0. Each fails the CPU tier on size or runtime,
each is Apache-2.0 or MIT, and each is a *page-level document* model rather than
an element-level transcriber. Their Stage A quality screen is **not complete on
this host** (see §3, deviations): WP-3.8 must measure them on the reference GPU
before the pack decision, and the pack must still clear the methodology §8.6
margin over the CPU default tier.

**Screened out.** Florence-2 base and large: measured, and out on the primary
metric (the `<OCR>` task truncates dense A4 pages); base additionally fails O4's
no-text criterion on all four blank pages. OCRia, OXR-1.0, and `gety-ocr-v0`:
licence. dots.ocr: supplemental terms not cleared. olmOCR-7B: English-only and
outside both tiers' size limit. Tesseract 5 and `ocrs`: licence allowed, priced
under the ADR-0019 runtime-cost rule, no Stage A run here.

**Follow-ups for WP-3.8.** (a) Port PP-OCRv6 tiny and medium to the product
manifest and measure O1-O4 on T1 CPU-only with the quantization matrix.
(b) Recompute retrieval impact with `seeky-eval` on the scanned-document query
slice (methodology §2.5) instead of the proxy in §1.2. (c) Measure the three GPU
finalists on the reference GPU, including PaddleOCR-VL's page pipeline (layout
detection plus per-region VLM calls). (d) Re-run O4's no-text criterion on a
larger blank/no-text slice: four pages cannot resolve a 1 % threshold.

**Proposed decision-log entry** (the orchestrator records it; a worker does not
edit shared records): "WP-2.11 Stage A measures retrieval impact with a
deterministic anchored-phrase BM25 proxy over cached OCR text, because the
scanned-document query slice with judged qrels does not exist yet. The proxy is
screening evidence only; Stage B/C recompute retrieval impact with
`seeky-eval`."

**Work-package status.** WP-2.11 is **In progress**, not Done: the CPU tier is
complete, the GPU tier's Stage A quality screen needs a GPU host. What remains
is exactly §4 (c) and (d).

## 5. Reproduction

Payloads, transcripts, weights, and caches stay under
`%LOCALAPPDATA%\seeky-dev\wp211\`; only the sanitized tables and this report are
committed. `tables.md` is generated by `ocr-screen --tables` from
`results/ocr-screen.json`, so no number in it is typed by hand.

Re-running a candidate is free while its cache entry exists: the driver
consults `cache/stage-a/<candidate>/<revision>/<fp32>/<input_sha256>/` before it
builds a runtime, and the offline guard makes an accidental download fail loudly
instead of stalling the screen.
