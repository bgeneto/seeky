# 2026-12-27 — indexing: the threads and cores of the two speed modes

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-27-economical-and-full-speed-modes](../../../plans/2026-12-27-economical-and-full-speed-modes/plan.md), step S2.5; SPEC-0007 R2, R3, R6, R32 |
| Hypothesis | A few threads on efficient cores need at most 40 % of the power of today's default mode and no more energy for each passage; all cores together are the fastest |
| Gate(s) | S5 (reported) |
| Decision | Default: **4 threads on efficient cores** (EcoQoS). Full speed: **one thread for each physical core, high quality of service**. OCR gets no exception for the graphics card. S5 is missed in both modes, as before |
| Commit | Modes: `65f9e71e`. Searches while indexing: `207d9ff7` and the option `--indexing-mode`, which is committed with this report |
| Config hash | none; the models that ship (text `bekko-a8m`, OCR `ppocrv6-tiny`) |
| Hardware tier | T2 workstation: Intel Core Ultra 7 270K Plus (8 performance and 16 efficient cores, 24 logical processors), RTX 3090, Windows 11 |

## 1. Setup

- `seeky-bench modes` ran 24 cases in 4 rounds, in a new random order each round (seed 20261227), until each had 3 accepted runs: 72 accepted, 7 rejected.
  A run is rejected when the processor package draws more than 60 W before it, or when its power at rest differs by more than 8 W before and after. All 7
  were rejected for the second reason. Before the accepted runs the package drew 20 to 29 W.
- **Text:** 128 made-up passages of 900 to 1,400 characters, always the same, again and again for 5 s. They consist of common words. The model is three to four
  times as fast with them as with the passages of the corpus in [measurements.md](../../../plans/2026-12-27-economical-and-full-speed-modes/measurements.md), on
  the processor and on the card alike. So these numbers compare the cases with each other; they are not the speed of a real folder.
- **OCR:** the page of the speed test of the application, again and again for 5 s.
- **Engine:** 901 files of the generated corpus `sdc-s`, without PDF files and pictures, a new index for each run.
- "Above rest" is the mean power of the run minus the power at rest before and after it. "Busy cores" is the processor time of the program for each second.
  "On efficient cores" is the share of the busy time of the whole system above rest.
- Values are the median, with the range of the 3 runs in brackets. All runs, also the rejected ones: [`runs.json`](runs.json); the table that the script
  wrote: [`summary.md`](summary.md).

## 2. Results

### Text model on the processor

| Threads | Passages/s | Processor above rest | Against today's default | Energy per 1,000 | Busy cores | On efficient cores |
|---|---:|---:|---:|---:|---:|---:|
| 12, no request (default today) | 238 (237 to 242) | 119 (117 to 123) W | 100 % | 494 (493 to 517) J | 8.1 | 35 % |
| 24, no request (full speed today) | 285 (278 to 295) | 145 (139 to 155) W | 122 % | 510 (498 to 525) J | 12.9 | 64 % |
| **4 efficient** | 90 (90 to 90) | 34 (34 to 35) W | 28 % | 376 (375 to 388) J | 3.6 | 100 % |
| 6 efficient | 124 (124 to 124) | 48 (44 to 51) W | 40 % | 387 (355 to 410) J | 5.0 | 94 % |
| 8 efficient | 150 (149 to 151) | 59 (57 to 60) W | 49 % | 391 (378 to 402) J | 6.1 | 88 % |
| 16 efficient | 220 (218 to 224) | 106 (105 to 108) W | 89 % | 477 (473 to 494) J | 9.7 | 70 % |
| 8 performance, CPU Sets | 222 (220 to 222) | 110 (109 to 115) W | 92 % | 496 (491 to 523) J | 6.1 | 0 % |
| **24, high quality** | 300 (295 to 301) | 162 (158 to 167) W | 136 % | 541 (536 to 554) J | 13.8 | 63 % |

### OCR on the processor

| Threads | Pages/s | Processor above rest | Against today's default | Energy per 1,000 | Busy cores | On efficient cores |
|---|---:|---:|---:|---:|---:|---:|
| 12, no request (default today) | 4.28 (4.25 to 4.34) | 70 (70 to 73) W | 100 % | 16,531 (16,265 to 16,792) J | 4.4 | 34 % |
| 24, no request (full speed today) | 4.46 (4.45 to 4.50) | 78 (77 to 80) W | 111 % | 17,340 (17,312 to 17,976) J | 6.4 | 57 % |
| **4 efficient** | 2.71 (2.67 to 2.71) | 27 (25 to 28) W | 39 % | 10,264 (9,197 to 10,375) J | 2.8 | 98 % |
| 6 efficient | 3.19 (3.18 to 3.21) | 32 (32 to 34) W | 46 % | 10,003 (9,983 to 10,652) J | 3.5 | 96 % |
| 8 efficient | 3.49 (3.49 to 3.52) | 37 (36 to 40) W | 53 % | 10,585 (10,255 to 11,396) J | 4.1 | 95 % |
| 16 efficient | 3.99 (3.96 to 4.07) | 53 (52 to 54) W | 75 % | 13,225 (13,084 to 13,387) J | 5.8 | 84 % |
| 8 performance, CPU Sets | 4.25 (4.20 to 4.25) | 66 (64 to 68) W | 94 % | 15,476 (15,200 to 15,989) J | 3.4 | 5 % |
| **24, high quality** | 4.57 (4.52 to 4.57) | 83 (79 to 85) W | 119 % | 18,237 (17,501 to 18,644) J | 6.1 | 54 % |

### The graphics card, and the whole engine as it is today

"EcoQoS" is the request for the one thread that feeds the card.

**Correction, 2026-12-27.** The energy of the card in this table is too small. After its work the card keeps a high clock for many seconds and
still draws 36 to 174 W, and the tool took that as its power at rest. The tool now waits until the card has fallen, and the four cases of the model
alone were measured again, with two cases on the processor beside them ([`card-again.json`](card-again.json), three accepted runs each):

| Work | Units/s | Processor above rest | Card above rest | Energy per 1,000, processor + card | Published before |
|---|---:|---:|---:|---:|---:|
| Text, card | 685 (672 to 686) | 16 (7 to 21) W | 221 (217 to 221) W | 341 (332 to 360) J | 249 J |
| Text, card, EcoQoS | 631 (630 to 634) | 20 (12 to 22) W | 221 (217 to 223) W | 377 (374 to 381) J | 266 J |
| Text, 4 efficient cores | 90 (89 to 90) | 37 (36 to 38) W | not used | 411 (405 to 421) J | 376 J |
| OCR, card | 5.58 (5.55 to 5.65) | 21 (19 to 23) W | 84 (83 to 94) W | 18,847 (18,487 to 20,675) J | 13,881 J |
| OCR, card, EcoQoS | 5.72 (5.57 to 5.76) | 15 (13 to 18) W | 87 (86 to 90) W | 18,137 (17,584 to 18,509) J | 12,920 J |
| OCR, 4 efficient cores | 2.71 (2.70 to 2.72) | 26 (26 to 30) W | not used | 9,721 (9,460 to 11,098) J | 10,264 J |

The engine cases cannot be repeated, because the engine has changed since. With the power before each run as the only rest, the same runs give 1,295
instead of 1,239 J for the default mode and 1,330 instead of 1,251 J for full speed. The numbers of the processor do not depend on the error. The
table as it was published:

| Work | Units/s | Processor above rest | Card above rest | Energy per 1,000, processor + card |
|---|---:|---:|---:|---:|
| Text, card | 688 (684 to 691) | 19 (16 to 20) W | 152 (150 to 156) W | 249 J |
| Text, card, EcoQoS | 634 (626 to 635) | 14 (11 to 14) W | 155 (153 to 155) W | 266 J |
| Text, 4 efficient cores | 90 (90 to 90) | 34 (34 to 35) W | not used | 376 J |
| OCR, card | 5.56 (5.56 to 5.59) | 19 (17 to 20) W | 58 (22 to 58) W | 13,881 J |
| OCR, card, EcoQoS | 5.72 (5.70 to 5.75) | 17 (16 to 18) W | 57 (57 to 61) W | 12,920 J |
| OCR, 4 efficient cores | 2.71 (2.67 to 2.71) | 27 (25 to 28) W | not used | 10,264 J |
| Engine, card, default | 84.0 (83.6 to 84.7) | 19 (18 to 19) W | 86 (85 to 86) W | 1,239 J |
| Engine, card, full speed | 84.9 (83.5 to 86.5) | 20 (18 to 20) W | 85 (78 to 90) W | 1,251 J |
| Engine, CPU, default | 82.7 (82.5 to 86.1) | 69 (68 to 70) W | not used | 824 J |
| Engine, CPU, full speed | 83.2 (82.2 to 83.4) | 72 (71 to 74) W | not used | 863 J |

### A search while Seeky indexes (S5)

`seeky-bench perf`, hybrid stage, 1,200 searches in each run on the index of `sdc-smoke`, while the files of `sdc-s` are added to it; CPU only, 3 runs in turns.
The placement of threads is not connected to the engine yet, so this is the state **before** Wave 3. "New" searches go through the text model; "known" ones
have their vector in the cache.

| Mode | Search | p95 alone | p95 while indexing | Ratio (budget 1.5) |
|---|---|---:|---:|---:|
| Default | known | 6.1 (5.9 to 6.1) ms | 15.8 (15.6 to 15.9) ms | 2.6 (2.6 to 2.7) |
| Full speed | known | 6.3 (5.3 to 6.3) ms | 15.2 (15.0 to 15.9) ms | 2.5 (2.4 to 2.8) |
| Default | new | 6.6 (6.6 to 6.6) ms | 16.7 (15.8 to 17.3) ms | 2.5 (2.4 to 2.6) |
| Full speed | new | 6.5 (6.4 to 6.5) ms | 18.4 (17.7 to 18.7) ms | 2.8 (2.7 to 2.9) |

All values: [`search-while-indexing.json`](search-while-indexing.json).

## 3. Analysis

- **There is still no difference between the modes today.** The whole engine indexes 82.7 files/s in the default mode and 83.2 at full speed on the
  processor, and 84.0 and 84.9 with the card, inside each other's range.
- **Default: 4 threads.** They need 28 % of the power of today's default for text and 39 % for OCR. The limit of the plan is 40 %; 6 threads miss it for
  OCR (46 %) and are on the limit for text (40.4 %, with the limit inside the range of the runs), and 8 threads miss it for both. The energy for each passage or page is the same with 4, 6, and 8 within the ranges, so more threads buy time and
  not energy. The price is time: 38 % of the passages and 63 % of the pages per second of today's default.
- **Full speed: all cores.** 24 threads with high quality of service are 1.26 times as fast as today's default for text and 1.07 times for OCR. Performance cores
  alone are slower than today's default for text (222 against 238 passages/s), so they alone cannot be full speed. For text, the request for high
  quality is not faster than 24 threads without it: the ranges touch. It is there for a minimized window, which was not measured.
- **Full speed against the new default:** 3.3 times for text. **For OCR it is 1.7 times, below the 2 times of the plan.** OCR keeps at most about 6
  cores busy however many threads it gets. Reading the next page while the current one is recognized (S4.3, S4.4) is what can help there.
- **EcoQoS alone holds up to 8 threads.** The busy time on efficient cores is 100 % with 4 threads, 94 % with 6, 88 % with 8, and 70 % with 16 for text. No CPU
  Sets are needed for 4.
- **The two readings of the cores agree for few threads and not for many.** With 4 threads the thread that asks was on an efficient core in every sample, and the
  system says 97 to 100 %. With 16 threads for text it was there in every sample too, and the system says 68 to 73 %. So the check in the running
  application (S3.4) is good for the default mode, and must not be read as the share of a plan with many threads.
- **The card and energy, text.** When it always has work, the card needs **less** energy for each passage than 4 efficient cores (341 against 411 J for
  1,000, measured again; first published as 249 against 376), at 221 W above rest. In the engine it waits most of the time, and then it needs more than the processor does today (about 1,300 against 824 J for 1,000 files). So
  "the default leaves the card alone" is right for the engine as it is. It is not a law: if Wave 4 keeps the card at work, S5.1 has to compare again.
- **The card and energy, OCR.** The card needs 18,100 to 18,800 J for 1,000 pages (measured again; first published as 12,900 to 13,900), more than today's default
  (16,500 J) and almost twice as much as 4 efficient cores (9,700 J). The exception that the plan allows for OCR has no ground.
- **S5 is missed in both modes**, as in the last reports. In time, a search takes 15 to 19 ms at p95 while Seeky indexes, and S2 allows 120 ms. The value 5.8 of the
  [last report](../2026-12-27-search-plan-end/report.md) was read with 8 processors and a larger index, and cannot be compared.

### What these numbers do not prove

- One desktop, one processor, the power plan "High performance" of Windows. On a processor with one kind of core, the default has 4 threads with EcoQoS, and nobody has measured that (S5.2).
- The model alone is not the engine. How much time the new default needs for a folder can be measured only when the engine uses the plan (S3.1).
- "Above rest" fits a computer that is on anyway. With the power at rest counted, 4 threads and today's default need the same for text (612 and 603 J for 1,000
  passages), and 4 threads less for OCR (18,500 and 21,500 J for 1,000 pages).
- The power of the card at rest falls slowly after it was used. This made the card's column wrong in all runs on the card, not only in some (see the correction),
  and less than zero in some runs on the processor; the processor's column does not depend on it.
- 5 s are too short to see a processor become slower because it is hot.
- The field `commit` that the program wrote in the runs for S5 named the checkout with the corpora, not the program. The table above has the right one.

## 4. Decision and follow-ups

- Step S2.6 of the plan writes the threads of both modes into an ADR: `DEFAULT_MAX_THREADS` stays 4. A second ADR says in which mode I3 is measured.
- S5.1 measures the whole engine in both modes, and compares the energy of the card and of the processor again.

## 5. Reproduction

```text
python tools/seeky-bench/scripts/modes.py --bench <seeky-bench> --cases <cases.json> --output <out> --rounds 3 --max-minutes 45
seeky-bench index --corpus sdc-smoke --config tools/seeky-bench/configs/app-cpu.json --data-dir <index> --output <out> --without-pdf
seeky-bench perf --corpus sdc-smoke --suite interference --stage hybrid --interference-corpus sdc-s --indexing-mode <default|full> --query-cache <warm|cold> --repetitions 30 --tier T2 --without-pdf --config tools/seeky-bench/configs/app-cpu.json --data-dir <index> --output <out>
```

The cases are in `runs.json`. The folder of the engine cases has every ninth file of `sdc-s`, in the order of the paths, without `.pdf` and `.png`.
