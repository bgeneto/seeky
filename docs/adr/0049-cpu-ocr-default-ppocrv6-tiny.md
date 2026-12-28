# ADR-0049 — CPU OCR default: PP-OCRv6 tiny, on by default (provisional)

- **Status:** Accepted (maintainer decision, 2026-11-30); superseded in part by
  [ADR-0130](0130-cpu-ocr-default-sumoocr-tiny.md) (decisions 1 and 4) and
  [ADR-0131](0131-an-ocr-pack-in-use-is-replaced-by-itself.md) (decision 2)
- **Date:** 2026-11-30
- **Amends:** [ADR-0037](0037-d2-default-download-350-mb.md) decision 2 (the
  CPU OCR pack is no longer an opt-in pack; D2 itself is unchanged)
- **Related:** [SPEC-0009](../specs/SPEC-0009-ocr-asset-pack.md) R1, R2, R5,
  R24, §4.5, §7 Q2; [SPEC-0008](../specs/SPEC-0008-document-extraction.md)
  R8, R24; [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md);
  [ADR-0019](0019-single-inference-engine.md),
  [ADR-0021](0021-no-generative-models-in-product.md),
  [ADR-0022](0022-permissive-license-gate.md),
  [ADR-0047](0047-release-1-0-decides-on-dev.md);
  [OCR screening report](../benchmarks/results/2026-11-29-ocr-screening/summary.md)

## Context

A PDF without a text layer is recorded as `ImageOnly` and is findable only by
its file name (SPEC-0008-R8, R24). PDFs are the main document type of Seeky's
users, and scanned PDFs are common among them. SPEC-0009 defers three choices
to WP-3.8 and its ADR (R5): the CPU default model, whether OCR is on by
default, and whether a GPU pack exists.

WP-2.11 screened eight candidates and kept three CPU finalists. On the 20-page
`dev` screening set they are statistically tied on accuracy:

| Candidate | CER | WER | Blank pages with output | Time per page | Download |
|---|---|---|---|---|---|
| PP-OCRv6 tiny det + rec (ONNX, Apache-2.0) | 0.70 % | 3.92 % | 0/4 | 1.34 s | 6.2 MB |
| PP-OCRv6 medium det + rec (ONNX, Apache-2.0) | 0.57 % | 3.06 % | 0/4 | 13.7 s | 138.6 MB |
| `Windows.Media.Ocr` (OS component) | 0.65 % | 3.32 % | 0/4 | 0.46 s | 0 MB |

The maintainer chose PP-OCRv6 tiny and asked for WP-3.8 to start.

## Decision

1. **CPU default model: PP-OCRv6 tiny**, detector plus recognizer, the
   official Paddle ONNX exports
   [`PaddlePaddle/PP-OCRv6_tiny_det_onnx`](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_det_onnx)
   at `2ba1506` and
   [`PaddlePaddle/PP-OCRv6_tiny_rec_onnx`](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx)
   at `2612ab3`, Apache-2.0 (ADR-0022 allowed). It runs on ONNX Runtime, the
   only inference engine (ADR-0019), on every platform. The manifest names the
   graphs, the preprocessing recipe, and the character dictionary (SPEC-0009-R2);
   no value is compiled in (R5).

2. **OCR is on by default** (`ocr.enabled = true`). The CPU OCR pack is a
   default asset: it is provisioned automatically after the default CPU set,
   without a user action. It is still its own pack under SPEC-0013's `OcrPack`
   class, reports its own download total against O3 (≤ 150 MB), and does
   **not** count toward D2 (ADR-0037's 350 MB budget and its measured set are
   unchanged). The user can turn OCR off in Settings; turning it off stops new
   OCR work and keeps lexical and semantic search of text layers unchanged.

3. **No GPU OCR pack for 1.0.** The GPU tier was never measured (no GPU host
   in WP-2.11), so SPEC-0009-R4 cannot be met. A GPU pack needs a new ADR.

4. **Provisional until WP-3.8 confirms it.** The screening set has 20 pages.
   WP-3.8 measures tiny on `dev` under ADR-0047 against O1 (≤ 2.0 s/page p95),
   O2 (≤ 1.0 GB added peak RSS), O3, and O4 (no invented text on blank pages,
   ≤ 0.5 % inserted words), plus S2/S5 while OCR runs. If tiny misses O1, O2, or
   O4, or medium beats it outside the confidence interval on the retrieval
   proxy, WP-3.8 writes a superseding ADR instead of shipping tiny.

5. **Transcription only.** OCR output enters the index only as the verbatim
   text of a page, in the text channel with `source = 'ocr'` (SPEC-0009-R10,
   R21, ADR-0021). No page pixel or transcribed text leaves the machine or
   reaches a log (R29).

## Consequences

- Positive: scanned PDFs and images become searchable by content once WP-3.8
  lands, with a 6.2 MB model that fits the CPU budget and ships on all
  platforms.
- Negative: indexing a folder of scanned PDFs costs about 1.3 s of background
  CPU per page; the governor and the semantic lane schedule it (SPEC-0009-R22),
  and S2/S5 must hold while it runs.
- `Windows.Media.Ocr` is not used: it would be a Windows-only second path with
  its own behaviour and no macOS/Linux equivalent.
- SPEC-0009 §4.5 (`ocr.enabled` default) and §7 Q2 are resolved by this ADR;
  the plan's §13 rows for the OCR default and the GPU pack are decided.
- Until WP-3.8 is implemented, nothing changes for users: scanned pages stay
  `ImageOnly`.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| PP-OCRv6 medium | Ties on accuracy within the screening noise at 10× the time per page and 22× the download |
| `Windows.Media.Ocr` | Fastest and free, but Windows-only and outside the ONNX Runtime path; a second platform-specific behaviour |
| OCR off by default, opt-in pack | Scanned PDFs are a main use case; the 6.2 MB pack and background-lane scheduling keep the cost small |
| Wait for the full Stage B/C before choosing | Blocks WP-3.8 integration; decision 4 keeps the choice reversible |

## Evidence

[OCR screening report](../benchmarks/results/2026-11-29-ocr-screening/summary.md)
(WP-2.11, `dev` only); candidates §5.
