# ADR-0130 — OCR default: SumoOCR tiny in FP32

- **Status:** Proposed; it is accepted only after the effect on search is measured (plan step S3.3)
- **Date:** 2026-12-27
- **Supersedes in part:** [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md) (decision 1, the model; decision 4, which is done;
  and in decision 2 the words "provisioned automatically … without a user action")
- **Related:** [ADR-0129](0129-a-new-ocr-model-does-not-read-pages-again.md), [ADR-0021](0021-no-generative-models-in-product.md),
  [ADR-0022](0022-permissive-license-gate.md), [ADR-0125](0125-the-default-is-economical-and-full-speed-is-fast.md),
  SPEC-0009, SPEC-0013, plan `2026-12-27-sumoocr-default`

## Context

The default OCR model is PP-OCRv6 tiny (ADR-0049). SumoOCR tiny (Apache-2.0) is derived from it, with a recognizer for
documents in Latin script. It was compared as deployed, on the processor in both speed modes and on a graphics card, by
speed, energy, and quality together
([report](../benchmarks/results/2026-12-27-ocr-sumoocr/report.md)). In FP32 it is faster (+35 %, +32 %, +50 %), needs less
energy (−27 %, −24 %, −32 %), reads Portuguese equally well, English clearly better, and the other four languages at least as
well. It is smaller (4.2 MB, not 6.2 MB), and it keeps budget O2 on the card, which the model of today misses.

It knows 756 characters, not 6,904. It cannot read Chinese, Japanese, or Greek, and it lacks about 250 signs, such as ∂ and ∫.
The maintainer accepted both losses on 2026-12-27: Latin script is enough for OCR, and a search does not contain Greek
letters or mathematical signs.

## Decision

1. **The default OCR model is SumoOCR tiny in FP32**, detector and recognizer, made from the published INT8 files at the
   revision `09471fb1` of `docsumo/sumoOCR-tiny`. Seeky's own conversion takes out the quantization steps. The recipe names the
   hashes of the source and of the result. The same files serve the processor and the card.
2. **Its values come from the manifest**: line height, normalization, thresholds, and the characters (SPEC-0009-R2). No value is
   compiled in.
3. **The pack replaces the pack of today.** There is one OCR pack. An installation that has the old one keeps using it until the
   user downloads the new one. Nothing is downloaded without the user (P3).
4. **Pages that were read stay** (ADR-0129).
5. ADR-0049 decision 2 (OCR is on by default), decision 3 (no pack of its own for the graphics card), and decision 5 (only
   transcription) stay.

## Consequences

- A scan in Chinese, Japanese, or Greek is found by its name only, if it is read after the change. In a check with made-up
  pages the new model gave no text at all for these scripts, so nothing wrong enters the index. For Cyrillic both models give
  wrong Latin letters, and the new one gives fewer.
- A Greek letter or a sign in a Latin line becomes a similar Latin letter or digit. The words around it are read as before.
- Text layers of PDF files are not affected: they never pass through OCR.
- Seeky ships files that upstream does not publish. The recipe, the parity check, and the notice about the change
  (Apache-2.0, section 4b) are ours to keep.
- `Auto` has no speed measurement for the new model, so OCR runs on the processor until the speed test runs again.
- README and changelog say which scripts OCR reads.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep PP-OCRv6 tiny | Slower and more energy in each way to run, for characters that the product does not need |
| INT8 as published | At full speed on the processor slower than the model of today; on the card no energy saved |
| INT8 for the default mode, FP32 for the rest | Another 2 kJ per 1,000 pages, for a second set of files and texts that differ by 2 % |
| FP16 on the card | A little better there, but its text differs most from that of the processor (4.7 % of the characters) |
| Offer both packs | A choice that few can make, and two models to keep; it can come later if someone needs the other scripts |

## Evidence

- [Comparison of the models](../benchmarks/results/2026-12-27-ocr-sumoocr/report.md) of 2026-12-27.
- The check with made-up pages: plan `2026-12-27-sumoocr-default`, "Context and goal".
- The effect on search: pending, plan step S3.3.
