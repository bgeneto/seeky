# ADR-0130 — OCR default: SumoOCR tiny in FP32

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation)
- **Date:** 2026-12-28
- **Supersedes in part:** [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md) (decision 1, the model; decision 4, which is done)
- **Related:** [ADR-0129](0129-a-new-ocr-model-does-not-read-pages-again.md),
  [ADR-0131](0131-an-ocr-pack-in-use-is-replaced-by-itself.md), [ADR-0021](0021-no-generative-models-in-product.md),
  [ADR-0022](0022-permissive-license-gate.md), [ADR-0125](0125-the-default-is-economical-and-full-speed-is-fast.md),
  SPEC-0009, SPEC-0013, plan `2026-12-27-sumoocr-default`

## Context

The default OCR model is PP-OCRv6 tiny (ADR-0049). SumoOCR tiny (Apache-2.0) is derived from it, with a recognizer for
documents in Latin script. It was compared as deployed, on the processor in both speed modes and on a graphics card, by
speed, energy, and quality together
([report](../benchmarks/results/2026-12-27-ocr-sumoocr/report.md)). In FP32 it reads Portuguese equally well, English clearly
better, and the other four languages at least as well, and its weights are smaller (4.2 MB, not 6.2 MB). With the code that ships
it (SPEC-0009 v0.21, [measured again](../benchmarks/results/2026-12-28-ocr-search-effect/report.md) for both models):

| | Pages per second | Energy of a page |
|---|---:|---:|
| Default mode, processor | +33 % | −29 % |
| Full speed, processor | +31 % | −24 % |
| Full speed, graphics card | +48 % | −31 % |

It adds less memory (700 MB instead of 819 MB on the processor, 536 MB instead of 920 MB on the card). O1 to O4 hold on this
computer, which is T2. T1, their tier, is not measured, O2 has no sample after the idle unload, and the 60 empty pages of O4b
cannot resolve 1 %.

One of the eight conditions of the comparison, number 6, was **not met as written**: it asked for a gain on a smaller page too.
It was read as not applying to these files, after the results were known (D6 of that plan). And the comparison has limits: one
computer, no processor without VNNI, no notebook, no Linux, and no photos of documents, tables, or pages with several columns.

The effect on search was measured with a new index for each model and nothing else different
([report](../benchmarks/results/2026-12-28-ocr-search-effect/report.md)). On the desk corpus nDCG@10
rises by 2.3 points over 988 questions and by 19.9 points [+9.5, +30.8] on the 52 questions about a scanned page, and no group loses more than
2.0 points. These 52 questions are about scans that a program made, so they say little about how large the gain is on real ones. On 120 pages of printed books (clean, scanned, and
poor) the place of the right page is the same for all 240 questions; both models miss less than 0.3 % of the words there, so this set could only have shown
a loss. Photos of documents, tables, and several columns stay unmeasured here too.

It knows 756 characters, not 6,904. It cannot read Chinese, Japanese, or Greek, and it lacks about 250 signs, such as ∂ and ∫.
The maintainer accepted both losses on 2026-12-27: Latin script is enough for OCR, and a search does not contain Greek
letters or mathematical signs.

## Decision

1. **The default OCR model is SumoOCR tiny in FP32**, detector and recognizer, made from the published INT8 files at the
   revision `09471fb1` of `docsumo/sumoOCR-tiny`. Seeky's own conversion takes out the quantization steps. The recipe names the
   hashes of the source and of the result. The same files serve the processor and the card.
2. **Its values come from the manifest**: line height, normalization, thresholds, and the characters (SPEC-0009-R2). No value is
   compiled in.
3. **The pack replaces the pack of today.** There is one OCR pack. An installation that uses the old one gets the new one by
   itself, and reads with the old one until then (ADR-0131).
4. **Pages that were read stay** (ADR-0129).
5. ADR-0049 decision 2 (OCR is on by default), decision 3 (no pack of its own for the graphics card), and decision 5 (only
   transcription) stay.

## Consequences

- A scan in Chinese, Japanese, or Greek is found by its name only, if it is read after the change. On six clean made-up pages in
  these scripts the new model gave no text at all; poor scans were not tried and may give wrong letters. For Cyrillic (two
  such pages) both models give wrong Latin letters, and the new one gives fewer.
- A Greek letter or a sign in a Latin line becomes a similar Latin letter or digit. The words around it are read as before.
- Text layers of PDF files are not affected: they never pass through OCR.
- An index that exists keeps its texts (ADR-0129), so the gain in search reaches only files that are new or changed.
- Seeky ships files that upstream does not publish. The recipe, the parity check, and the notice about the change
  (Apache-2.0, section 4b) are ours to keep.
- `Auto` has no speed measurement for the new model. ADR-0131 has it measured once where the old one was.
- README and changelog say which scripts OCR reads.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep PP-OCRv6 tiny | Slower and more energy in each way to run, for characters that the product does not need |
| INT8 as published | At full speed on the processor slower than the model of today; on the card no energy saved |
| INT8 for the default mode, FP32 for the rest | Another 2 kJ per 1,000 pages, for a second set of files whose texts differ from those of FP32 |
| FP16 on the card | A little better there, but its text differs most from that of the processor (4.7 % of the characters) |
| Offer both packs | A choice that few can make, and two models to keep; it can come later if someone needs the other scripts |

## Evidence

- [Comparison of the models](../benchmarks/results/2026-12-27-ocr-sumoocr/report.md) of 2026-12-27.
- The check with made-up pages: plan `2026-12-27-sumoocr-default`, "Context and goal".
- [The effect on search](../benchmarks/results/2026-12-28-ocr-search-effect/report.md) of 2026-12-28, plan step S3.3.
