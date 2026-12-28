# 2026-12-27 — OCR: SumoOCR tiny against PP-OCRv6 tiny

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-27-ocr-model-comparison](../../../plans/2026-12-27-ocr-model-comparison/plan.md); SPEC-0009 |
| Hypothesis | The authors report 2.7 times as many pages per second and a higher word F1 than PP-OCRv6 tiny. Does it hold in Seeky's engine, on x86, together with the energy? |
| Gate(s) | O1, O2, O4; the eight conditions of the plan |
| Decision | SumoOCR tiny in **FP32** passes the conditions on quality, energy, invented text, budgets, the card, and all three together (1, 2, 3, 5, 7, 8). It loses characters (4), which the maintainer accepted for Chinese, Japanese, and Greek, but not yet for about 250 signs. Condition 6 is not met as it was written (section 3). So it is **recommended to the maintainer as a decision**, not as a plain replacement. The published INT8 files fail condition 8. Nothing that ships changes with this report |
| Commit | `seeky-bench`: `f2e0383a`; energy tool: `ba75bd4e` |
| Config hash | none; each arm is a pack with its own manifest, written by `ocr_compare packs` |
| Hardware tier | T2 workstation: Intel Core Ultra 7 270K Plus (8 performance and 16 efficient cores), RTX 3090, Windows 11 |

## 1. The answer

Speed counts only together with energy and quality (D4 of the plan). Each row is compared with today's model run the same way:

| How it runs | Model | Pages/s | Power above rest | Energy per 1,000 pages | Wrong characters, print | Word F1, forms pt | Word F1, forms en | Condition 8 |
|---|---|---:|---:|---:|---:|---:|---:|---|
| Default mode, processor | PP-OCRv6 tiny (today) | 2.02 | 29 W | 14.0 kJ | 0.39 % | 91.1 | 73.4 | base |
| Default mode, processor | SumoOCR INT8, as published | 2.64 (+31 %) | 22 W | 8.3 kJ (−41 %) | 0.15 % | 91.5 | 77.2 | pass |
| Default mode, processor | SumoOCR FP32 | 2.73 (+35 %) | 28 W | 10.3 kJ (−27 %) | 0.14 % | 91.8 | 77.2 | pass |
| Full speed, processor | PP-OCRv6 tiny (today) | 3.12 | 81 W | 25.8 kJ | 0.39 % | 91.1 | 73.4 | base |
| Full speed, processor | SumoOCR INT8, as published | 2.81 (−10 %) | 70 W | 24.7 kJ (−4 %) | 0.15 % | 91.5 | 77.2 | **fail** |
| Full speed, processor | SumoOCR FP32 | 4.14 (+32 %) | 81 W | 19.6 kJ (−24 %) | 0.14 % | 91.8 | 77.2 | pass |
| Full speed, card | PP-OCRv6 tiny (today) | 3.38 | 95 W | 28.1 kJ | 0.40 % | 91.0 | 73.0 | base |
| Full speed, card | SumoOCR INT8, as published | 5.16 (+53 %) | 148 W | 28.8 kJ (+2 %) | 0.16 % | 91.6 | 77.3 | pass |
| Full speed, card | SumoOCR FP32 | 5.06 (+50 %) | 96 W | 19.2 kJ (−32 %) | 0.15 % | 91.6 | 76.9 | pass |
| Full speed, card | SumoOCR FP16 | 5.39 (+60 %) | 91 W | 17.0 kJ (−40 %) | 0.22 % | 91.8 | 77.3 | pass |

- "Default mode" has 4 threads on efficient cores, "full speed" 24 threads, as in the application (ADR-0125). The card is the RTX 3090 with WebGPU. Power and energy are those of the
  processor and the card together, above the power at rest.
- **FP32 is better in all three ways to run.** It is faster, needs less energy for a page, and reads at least as well.
- **INT8 as published is not.** At full speed on the processor it is slower than today's model, and on the card it is faster but saves no energy: it needs
  half as much power again. In the default mode it needs the least energy of all.
- **FP16 on the card** is a little faster than FP32 and needs a little less energy. But its text differs most from that of the processor (section 3), and it would be a
  second set of files, for the card only.
- **In Portuguese the quality is a tie.** Both intervals contain zero. English is clearly better, French and Italian forms are better, and Spanish, French, and German print has
  slightly fewer errors.

## 2. Setup

- **Models.** PP-OCRv6 tiny as shipped (FP32, 6.2 MB). `docsumo/sumoOCR-tiny`, revision `09471fb1`, Apache-2.0, INT8, 1.9 MB. The FP32 (4.2 MB) and FP16 (2.2 MB)
  files were made from the published INT8 files by taking out the quantization steps (`ocr_compare packs`); their repository has none.
- **Pages.** 120 printed pages with known text (books in the public domain; clean, scanned, and poor; 24 for each of five languages) and 300 real scanned forms (XFUND and
  FUNSD, 50 for each of six languages). The forms are only downloaded for the measurement; no page and no text of them is in the repository.
- **Quality.** Every arm read all 420 pages twice and gave the same text both times; five arms did so on the card too. Differences have 95 % intervals of a paired
  bootstrap over pages (10,000 draws).
- **Energy.** 30 pages from all sets, each round over them finished, at least 20 s, three accepted runs in random order. The rows for the processor in section 1
  are from one session that waited for at most 32 W at rest. The session before it had the usual limit of 60 W and is not used, because the computer was in use for most of
  it (25 to 46 W at rest, median 37). It gives the same verdicts ([`energy-processor-not-quiet.json`](energy-processor-not-quiet.json)). The runs on the card, of the other arms,
  and of the number of threads had the limit of 60 W; their median at rest was 22 to 27 W.
- The first runs on the card are thrown away, because the tool read the card's power at rest too high (D5 of the plan).

## 3. Results

### Speed and energy

Median and range of the accepted runs. 3 runs on the processor and 4 on the card were rejected, because the power at rest had moved.

| Case | Runs | Pages/s | Processor above rest, W | Card above rest, W | Processor + card, kJ per 1,000 pages |
|---|---:|---:|---:|---:|---:|
| `current default` | 3 | 2.02 (2.01 to 2.02) | 28 (25 to 29) | 1 (1 to 2) | 14.0 (13.2 to 15.0) |
| `current full` | 3 | 3.12 (3.12 to 3.13) | 80 (80 to 83) | 1 (0 to 1) | 25.8 (25.6 to 27.0) |
| `sumo default` | 3 | 2.64 (2.64 to 2.64) | 21 (20 to 22) | 1 (0 to 1) | 8.3 (7.7 to 8.9) |
| `sumo full` | 3 | 2.81 (2.79 to 2.81) | 69 (64 to 69) | 1 (1 to 1) | 24.7 (23.2 to 24.9) |
| `sumo-fp32 default` | 3 | 2.73 (2.73 to 2.74) | 27 (23 to 27) | 1 (1 to 2) | 10.3 (8.8 to 10.4) |
| `sumo-fp32 full` | 3 | 4.14 (4.12 to 4.15) | 80 (79 to 85) | 1 (1 to 1) | 19.6 (19.4 to 20.7) |
| `current card` | 3 | 3.38 (3.38 to 3.40) | 18 (18 to 20) | 77 (76 to 77) | 28.1 (28.1 to 28.6) |
| `current-fp16 card` | 3 | 3.65 (3.64 to 3.65) | 19 (18 to 22) | 67 (64 to 68) | 23.6 (23.5 to 23.9) |
| `sumo card` | 3 | 5.16 (5.13 to 5.20) | 21 (17 to 22) | 127 (126 to 131) | 28.8 (28.3 to 28.8) |
| `sumo-fp32 card` | 3 | 5.06 (5.06 to 5.08) | 17 (16 to 19) | 78 (77 to 80) | 19.2 (18.2 to 19.2) |
| `sumo-fp16 card` | 3 | 5.39 (5.37 to 5.44) | 16 (15 to 22) | 75 (74 to 75) | 17.0 (16.6 to 17.5) |

### Time of a page and memory

Median of three runs over the same 30 pages, with the threads that `seeky-bench ocr` takes by itself:

| Model | On | Page, median | Page, p95 (O1) | Detector | Recognizer | Memory added (O2) |
|---|---|---:|---:|---:|---:|---:|
| PP-OCRv6 tiny (today) | processor | 345 ms | 479 ms | 125 ms | 187 ms | 861 MB |
| SumoOCR INT8, as published | processor | 340 ms | 420 ms | 162 ms | 153 ms | 716 MB |
| SumoOCR FP32 | processor | 255 ms | 327 ms | 121 ms | 109 ms | 710 MB |
| PP-OCRv6 tiny (today) | card | 275 ms | 414 ms | 74 ms | 171 ms | 1057 MB (**over 1,000**) |
| SumoOCR INT8, as published | card | 201 ms | 277 ms | 76 ms | 91 ms | 644 MB |
| SumoOCR FP32 | card | 184 ms | 255 ms | 72 ms | 81 ms | 849 MB |
| SumoOCR FP16 | card | 173 ms | 243 ms | 67 ms | 77 ms | 575 MB |

- All arms meet O1 (2,000 ms) and, on the processor, O2 (1,000 MB). **Today's model misses O2 on the card**; the new one does not.
- The INT8 detector is the slow part: it needs a third more time than the same detector in FP32.

### Quality of the recommended files, against today's model, on the processor

Less than zero is better for the wrong characters, more than zero for the F1. Portuguese and English may lose at most 0.5 and 1.0 points at the end of the interval.

| Model | Language | Wrong characters, print (points) | Word F1, forms (points) | Condition 1 |
|---|---|---:|---:|---|
| SumoOCR FP32 | pt | −0.06 [−0.12, +0.01] | +0.63 [−0.25, +1.54] | pass |
| SumoOCR FP32 | en | −0.69 [−0.96, −0.50] | +3.76 [+2.23, +5.30] | pass |
| SumoOCR FP32 | es | −0.15 [−0.30, −0.04] | +0.41 [−0.21, +0.99] | pass |
| SumoOCR FP32 | fr | −0.27 [−0.39, −0.16] | +1.13 [+0.13, +2.04] | pass |
| SumoOCR FP32 | de | −0.08 [−0.12, −0.04] | +0.37 [−0.39, +1.21] | pass |
| SumoOCR FP32 | it |  | +1.22 [+0.16, +2.26] | pass |

All other values are in [`quality.json`](quality.json) and [`quality-card.json`](quality-card.json). INT8 on the processor, and INT8, FP32, and FP16 on the card pass this
condition too.

### The same page on the processor and on the card

Seeky may read one page on the card and the next on the processor. The words are counted without regard to their order:

| Files | Pages that differ, of 420 | Characters to change | Other words |
|---|---:|---:|---:|
| PP-OCRv6 tiny (today) | 278 | 0.13 % | 0.75 % |
| SumoOCR INT8 | 386 | 2.04 % | 2.08 % |
| SumoOCR FP32 | 239 | 0.15 % | 0.38 % |
| SumoOCR FP32 on the processor, FP16 on the card | 401 | 4.69 % | 3.52 % |

### The number of threads at full speed

Read after the first results, to see why INT8 is slow there. Pages per second, and energy per 1,000 pages:

| Model | 24 threads | 8 on performance cores | 4 on performance cores |
|---|---:|---:|---:|
| PP-OCRv6 tiny (today) | 3.10/s, 25.3 kJ | 2.97/s, 22.1 kJ | 2.43/s, 20.0 kJ |
| SumoOCR INT8, as published | 2.78/s, 24.3 kJ | 3.06/s, 17.6 kJ | 2.78/s, 13.4 kJ |
| SumoOCR FP32 | 4.12/s, 20.4 kJ | 3.98/s, 16.0 kJ |  |

INT8 is fastest with 8 threads, and then as fast as today's model with 24, with less energy. FP32 is faster than both with either number of threads; with 8 it keeps 97 % of its
speed and needs a fifth less energy. This decides nothing here, but the number of threads for OCR at full speed (ADR-0125) deserves a second look.

### The other arms

| Arm | Energy of the processor per page, default mode | Condition 1 | What it says |
|---|---:|---|---|
| `current-1280` | −24 % | fail | a smaller page is cheaper, and loses 2.8 to 4.5 points on the forms in five languages |
| `sumo-1280` | −55 % | fail | the new model on the smaller page still loses 1.9 to 3.9 points there |
| `sumo-det` | −6 % | fail | the new detector alone gives no gain |

### The conditions of the plan

| Condition | SumoOCR FP32 | SumoOCR INT8 |
|---|---|---|
| 1 Quality in each language | pass | pass |
| 2 At least 25 % less energy of the processor in the default mode | pass (−29 %) | pass (−43 %) |
| 3 No invented text | pass: no inserted word on clean pages, no text on 60 empty pages | the same |
| 4 No character lost | not met, accepted by the maintainer for scripts other than Latin (D3); see below | the same |
| 5 O1 and O2 | pass | pass |
| 6 The gain is the model's and not the smaller page's | **not met as written**; read as not applying (D6) | the same |
| 7 On the card at least as fast, and quality | pass | pass |
| 8 Speed, energy, and quality together, in three ways to run | **pass** | **fail** (full speed on the processor) |

- **Condition 6** asks that `sumo-1280` pass 1 and 2 against `current-1280`. It needs −41 % energy, but its interval for English print is
  −0.02 [−0.55, +0.53], and 0.5 was the limit. The plan did not say which arms the condition binds. Taken by its words, it
  stops every arm. Its reason, that a smaller page could be the finding, holds only for the arm with the smaller page, which fails condition 1 anyway; the arms recommended or refused
  here read a page of today's size. This reading (D6 of the plan) was written down after the result was known, so the maintainer should know of it.
- **`sumo-fp32` on the processor was added late** (D4), after a first run showed that it is fast. Conditions 1 to 6 are older than every result. Condition 7 was written after the quality on the
  processor was known, and condition 8 after the quality, the first energy runs on the processor, and the speeds on the card were known. Only the runs that decide on energy and speed came after all of them.

### Characters

Today's model reads 6,904 different characters, the new one 756.

- **Lost, 6,476:** all Chinese and Japanese (6,174), Greek (50), and about 250 signs and letters in special forms. Among them are mathematical signs such as ∂ ∇ ∫ ∈ ∩ ∪ and Greek letters in formulas,
  which matter in scientific scans. No test page has formulas. The maintainer accepted the loss of Chinese, Japanese, and Greek (D3); the signs were not part of that question.
- **New, 328:** 207 Latin letters (U+0180 to U+024F, for example the Romanian ș and ț) and 121 signs.
- All letters of Portuguese are in both.

## 4. Analysis

- **The claim of the authors holds in part.** They report 2.7 times the speed on one core of an Apple M4. Here the best file is 1.3 times as fast on the processor and 1.5 to 1.6 times on the card. INT8 does
  not pay on this processor when many threads work.
- **The code around the model matters more than the model for forms.** The authors' own package, with the same INT8 files, reaches 82.5 F1 on English forms and 93.7 on Portuguese
  ones; Seeky's engine reaches 77.2 and 91.5. They cut the lines from the full page and look twice at small print; Seeky cuts them from the reduced page. On printed pages
  no difference is shown in English (+2.36 [−0.79, +6.59] points of wrong characters).

### What these numbers do not prove

- One computer. A processor without VNNI, a notebook, another card, and Linux were not measured.
- The effect on search, photos of documents, tables, and several columns were not measured. A new default needs that confirmation (methodology §8).
- The FP32 files are our own conversion. Before they ship they need fixed hashes, a parity check, and the notice of the license.

## 5. Decision and follow-ups

- **Recommendation: replace PP-OCRv6 tiny with SumoOCR tiny in FP32, the same files for the processor and the card.** It is the only kind of file that passes
  condition 8 in all three ways to run, and its texts from the processor and the card agree as well as those of today's model. INT8 for the default mode would save another 2 kJ per 1,000 pages there, at the price of a second set.
- The maintainer decides whether the lost signs are acceptable.
- It needs its own plan and ADR (the default model, the languages, what happens to pages that are already read), and the maintainer publishes the files.
- Worth a plan of its own: cut the lines from the full page.

## 6. Reproduction

```text
python -m seeky_model_export.ocr_compare fetch | packs | pages | score      (in tools/model-export)
seeky-bench ocr --pages <set> --output <out> --text-dir <texts> --no-text 60 --repetitions 1 --seed 2026-12-27 --backend <cpu|webgpu>
python tools/seeky-bench/scripts/modes.py --bench <seeky-bench> --cases <cases.json> --output <out> --rounds 3 --max-minutes 120      (section 1, processor: also --quiet-watts 32)
```

The cases are in the `energy-*.json` files: [`energy-processor.json`](energy-processor.json) and [`energy-card.json`](energy-card.json) (section 1 and 3),
[`energy-threads.json`](energy-threads.json), [`energy-all-arms.json`](energy-all-arms.json) (the first session, with the arms of 1,280 px). Times and memory: [`time-memory.json`](time-memory.json).
